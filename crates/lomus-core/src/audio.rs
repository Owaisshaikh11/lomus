use crate::error::CoreError;
use crate::fs_ops::{FsOps, RealFsOps, retry_on_sharing_violation};
use lofty::config::WriteOptions;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::probe::Probe;
use lofty::tag::{Accessor, ItemKey, Tag, items::Timestamp};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoderOptions, well_known};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType, well_known::FORMAT_ID_WAVE};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

/// Supported audio extensions recognized during **Local Scan**.
pub const SUPPORTED_AUDIO_EXTENSIONS: &[&str] = &[
    "flac", "wav", "mp3", "opus", "aac", "m4a", "mp4", "ogg", "oga",
];

/// Standard embedded tag field names synchronized via `track_tags`.
pub const EMBEDDED_TAG_FIELDS: &[&str] = &[
    "title",
    "artist",
    "album",
    "album_artist",
    "track_number",
    "disc_number",
    "year",
    "genre",
    "isrc",
    "cover_art_hash",
];

/// Embedded cover art bytes paired with its SHA-256 hex digest and MIME type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverArtData {
    pub art_hash: String,
    pub mime_type: String,
    pub bytes: Vec<u8>,
}

/// Standard embedded audio tags synchronized via `track_tags`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EmbeddedTags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub track_number: Option<String>,
    pub disc_number: Option<String>,
    pub year: Option<String>,
    pub genre: Option<String>,
    pub isrc: Option<String>,
    pub cover_art: Option<CoverArtData>,
}

impl EmbeddedTags {
    /// Returns normalized `(field_name, value)` pairs for all 10 standard embedded tag fields.
    pub fn to_field_pairs(&self) -> Vec<(&'static str, Option<String>)> {
        vec![
            ("title", normalize_opt_tag(self.title.as_deref())),
            ("artist", normalize_opt_tag(self.artist.as_deref())),
            ("album", normalize_opt_tag(self.album.as_deref())),
            (
                "album_artist",
                normalize_opt_tag(self.album_artist.as_deref()),
            ),
            (
                "track_number",
                normalize_opt_tag(self.track_number.as_deref()),
            ),
            (
                "disc_number",
                normalize_opt_tag(self.disc_number.as_deref()),
            ),
            ("year", normalize_opt_tag(self.year.as_deref())),
            ("genre", normalize_opt_tag(self.genre.as_deref())),
            ("isrc", normalize_opt_tag(self.isrc.as_deref())),
            (
                "cover_art_hash",
                self.cover_art.as_ref().map(|c| c.art_hash.clone()),
            ),
        ]
    }

    /// Computes a deterministic SHA-256 hex digest of normalized embedded tags.
    pub fn digest(&self) -> String {
        let mut hasher = Sha256::new();
        for (field, value) in self.to_field_pairs() {
            hasher.update(field.as_bytes());
            hasher.update([0u8]);
            if let Some(v) = value {
                hasher.update([1u8]);
                hasher.update(v.as_bytes());
            } else {
                hasher.update([0u8]);
            }
            hasher.update([0xffu8]);
        }
        hex::encode(hasher.finalize())
    }

    /// Builds [`EmbeddedTags`] from a `(field_name -> value)` map and optional cover art bytes.
    pub fn from_field_map(
        fields: &BTreeMap<String, Option<String>>,
        cover_art: Option<CoverArtData>,
    ) -> Self {
        let get = |k: &str| -> Option<String> {
            fields.get(k).and_then(|v| normalize_opt_tag(v.as_deref()))
        };
        Self {
            title: get("title"),
            artist: get("artist"),
            album: get("album"),
            album_artist: get("album_artist"),
            track_number: get("track_number"),
            disc_number: get("disc_number"),
            year: get("year"),
            genre: get("genre"),
            isrc: get("isrc"),
            cover_art,
        }
    }
}

/// Audio stream identity, stream properties, and normalized tags extracted from a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioInspection {
    pub codec: String,
    pub stream_hash: String,
    pub duration_ms: Option<i64>,
    pub sample_rate_hz: Option<i32>,
    pub channels: Option<i16>,
    pub bit_depth: Option<i16>,
    pub tags: EmbeddedTags,
    pub tags_digest: String,
}

/// Returns `true` if `path` has a supported audio extension (case-insensitive).
pub fn is_supported_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            SUPPORTED_AUDIO_EXTENSIONS
                .iter()
                .any(|supported| ext.eq_ignore_ascii_case(supported))
        })
}

/// Inspects an audio file, returning its `(codec, stream_hash)`, audio properties, and tags.
pub fn inspect_audio_file(path: &Path) -> Result<AudioInspection, CoreError> {
    inspect_audio_file_with_ext(path, None)
}

/// Inspects an audio file using an optional extension hint (e.g. for `.part` staging files).
pub fn inspect_audio_file_with_ext(
    path: &Path,
    ext_hint: Option<&str>,
) -> Result<AudioInspection, CoreError> {
    let effective_ext = ext_hint.or_else(|| path.extension().and_then(|e| e.to_str()));
    let is_flac_ext = effective_ext.is_some_and(|ext| ext.eq_ignore_ascii_case("flac"));

    let (codec, stream_hash, duration_ms, sample_rate_hz, channels, bit_depth) =
        if is_flac_ext || starts_with_flac_magic(path) {
            inspect_flac_stream(path, effective_ext)?
        } else {
            inspect_non_flac_stream(path, effective_ext)?
        };

    let tags = read_embedded_tags(path, &codec, effective_ext)?;
    let tags_digest = tags.digest();

    Ok(AudioInspection {
        codec,
        stream_hash,
        duration_ms,
        sample_rate_hz,
        channels,
        bit_depth,
        tags,
        tags_digest,
    })
}

/// Copies `source_path` into `<library_root>/.lomus/tmp/`, writes `tags`, verifies the
/// audio-stream hash matches `(expected_codec, expected_stream_hash)`, and returns the temp path.
pub fn write_tags_to_temp_and_verify(
    library_root: &Path,
    source_path: &Path,
    expected_codec: &str,
    expected_stream_hash: &str,
    tags: &EmbeddedTags,
) -> Result<PathBuf, CoreError> {
    write_tags_to_temp_and_verify_with_fs(
        library_root,
        source_path,
        expected_codec,
        expected_stream_hash,
        tags,
        &RealFsOps,
    )
}

/// Copies `source_path` into `<library_root>/.lomus/tmp/` using `fs_ops` retry policy on read
/// sharing violations, writes `tags`, verifies the audio-stream hash, and returns the temp path.
pub fn write_tags_to_temp_and_verify_with_fs(
    library_root: &Path,
    source_path: &Path,
    expected_codec: &str,
    expected_stream_hash: &str,
    tags: &EmbeddedTags,
    fs_ops: &dyn FsOps,
) -> Result<PathBuf, CoreError> {
    let tmp_dir = library_root.join(".lomus").join("tmp");
    fs::create_dir_all(&tmp_dir)?;

    let ext = source_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("bin");
    let tmp_path = tmp_dir.join(format!("{}.{ext}", Uuid::new_v4()));
    let (copy_res, _) =
        retry_on_sharing_violation(fs_ops, || fs::copy(source_path, &tmp_path).map(|_| ()));
    if let Err(err) = copy_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.into());
    }

    let res = (|| -> Result<(), CoreError> {
        write_tags_in_file(&tmp_path, tags)?;
        let verified = inspect_audio_file(&tmp_path)?;
        if verified.codec != expected_codec || verified.stream_hash != expected_stream_hash {
            return Err(CoreError::StreamHashMismatch {
                path: source_path.to_path_buf(),
                expected: format!("{expected_codec}:{expected_stream_hash}"),
                actual: format!("{}:{}", verified.codec, verified.stream_hash),
            });
        }
        Ok(())
    })();

    if let Err(err) = res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    Ok(tmp_path)
}

fn starts_with_flac_magic(path: &Path) -> bool {
    use std::io::Read;
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic).is_ok() && &magic == b"fLaC"
}

type StreamIdentityTuple = (
    String,
    String,
    Option<i64>,
    Option<i32>,
    Option<i16>,
    Option<i16>,
);

fn inspect_flac_stream(
    path: &Path,
    ext_hint: Option<&str>,
) -> Result<StreamIdentityTuple, CoreError> {
    let tag = metaflac::Tag::read_from_path(path).map_err(|err| CoreError::AudioParse {
        path: path.to_path_buf(),
        message: err.to_string(),
    })?;

    let stream_info = tag
        .get_blocks(metaflac::BlockType::StreamInfo)
        .find_map(|block| match block {
            metaflac::Block::StreamInfo(info) => Some(info),
            _ => None,
        })
        .ok_or_else(|| CoreError::AudioParse {
            path: path.to_path_buf(),
            message: "missing STREAMINFO block".to_string(),
        })?;

    let duration_ms = if stream_info.sample_rate > 0 && stream_info.total_samples > 0 {
        Some(((stream_info.total_samples as u128 * 1000) / stream_info.sample_rate as u128) as i64)
    } else {
        None
    };

    let stream_hash = if stream_info.md5.iter().any(|&b| b != 0) {
        hex::encode(&stream_info.md5)
    } else {
        decode_flac_pcm_sha256(path, ext_hint)?
    };

    Ok((
        "flac".to_string(),
        stream_hash,
        duration_ms,
        Some(stream_info.sample_rate as i32),
        Some(stream_info.num_channels as i16),
        Some(stream_info.bits_per_sample as i16),
    ))
}

fn decode_flac_pcm_sha256(path: &Path, ext_hint: Option<&str>) -> Result<String, CoreError> {
    let (mut format, track_id, params) = open_symphonia_audio_track(path, ext_hint)?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&params, &AudioDecoderOptions::default())
        .map_err(|err| CoreError::AudioParse {
            path: path.to_path_buf(),
            message: format!("failed to initialize FLAC decoder: {err}"),
        })?;

    let mut hasher = Sha256::new();
    let mut pcm_bytes = Vec::new();
    let mut total_frames: usize = 0;

    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(err) => {
                return Err(CoreError::AudioParse {
                    path: path.to_path_buf(),
                    message: format!("FLAC packet read error: {err}"),
                });
            }
        };

        if packet.track_id != track_id {
            continue;
        }

        let decoded = decoder
            .decode(&packet)
            .map_err(|err| CoreError::AudioParse {
                path: path.to_path_buf(),
                message: format!("FLAC PCM decode error: {err}"),
            })?;

        if decoded.is_empty() {
            continue;
        }
        total_frames += decoded.frames();
        pcm_bytes.clear();
        decoded.copy_bytes_to_vec_interleaved(&mut pcm_bytes);
        hasher.update(&pcm_bytes);
    }

    if total_frames == 0 {
        return Err(CoreError::AudioParse {
            path: path.to_path_buf(),
            message: "FLAC has zero STREAMINFO MD5 and no decodable PCM frames".to_string(),
        });
    }

    Ok(hex::encode(hasher.finalize()))
}

fn inspect_non_flac_stream(
    path: &Path,
    ext_hint: Option<&str>,
) -> Result<StreamIdentityTuple, CoreError> {
    let (mut format, track_id, params) = open_symphonia_audio_track(path, ext_hint)?;
    let is_wave_container = format.format_info().format == FORMAT_ID_WAVE;
    let codec = map_symphonia_codec(&params, is_wave_container, path)?;

    let duration_ms = format
        .tracks()
        .iter()
        .find(|t| t.id == track_id)
        .and_then(|t| match (t.num_frames, params.sample_rate) {
            (Some(frames), Some(rate)) if rate > 0 => {
                Some(((frames as u128 * 1000) / rate as u128) as i64)
            }
            _ => None,
        });

    let sample_rate_hz = params.sample_rate.map(|r| r as i32);
    let channels = params.channels.as_ref().map(|c| c.count() as i16);
    let bit_depth = params.bits_per_sample.map(|b| b as i16);

    let mut hasher = Sha256::new();
    // For Ogg Vorbis/Opus, `extra_data` holds identification/setup headers (tags are stripped).
    if matches!(codec.as_str(), "opus" | "ogg")
        && let Some(extra) = params.extra_data.as_ref()
    {
        hasher.update(extra);
    }

    let mut packet_count: usize = 0;
    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(err) => {
                return Err(CoreError::AudioParse {
                    path: path.to_path_buf(),
                    message: format!("audio stream read error: {err}"),
                });
            }
        };

        if packet.track_id != track_id {
            continue;
        }
        packet_count += 1;
        hasher.update(&packet.data);
    }

    if packet_count == 0 {
        return Err(CoreError::AudioParse {
            path: path.to_path_buf(),
            message: "audio file contains no audio packets".to_string(),
        });
    }

    Ok((
        codec,
        hex::encode(hasher.finalize()),
        duration_ms,
        sample_rate_hz,
        channels,
        bit_depth,
    ))
}

fn open_symphonia_audio_track(
    path: &Path,
    ext_hint: Option<&str>,
) -> Result<
    (
        Box<dyn symphonia::core::formats::FormatReader>,
        u32,
        AudioCodecParameters,
    ),
    CoreError,
> {
    let file = File::open(path)?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = ext_hint.or_else(|| path.extension().and_then(|e| e.to_str())) {
        hint.with_extension(ext);
    }

    let format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|err| CoreError::AudioParse {
            path: path.to_path_buf(),
            message: format!("failed to probe audio format: {err}"),
        })?;

    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| CoreError::AudioParse {
            path: path.to_path_buf(),
            message: "no audio track found".to_string(),
        })?;

    let track_id = track.id;
    let params = match &track.codec_params {
        Some(CodecParameters::Audio(p)) => p.clone(),
        _ => {
            return Err(CoreError::AudioParse {
                path: path.to_path_buf(),
                message: "missing audio codec parameters".to_string(),
            });
        }
    };

    Ok((format, track_id, params))
}

fn map_symphonia_codec(
    params: &AudioCodecParameters,
    is_wave_container: bool,
    path: &Path,
) -> Result<String, CoreError> {
    let codec = match params.codec {
        well_known::CODEC_ID_FLAC => "flac",
        well_known::CODEC_ID_MP1 | well_known::CODEC_ID_MP2 | well_known::CODEC_ID_MP3 => "mp3",
        well_known::CODEC_ID_OPUS => "opus",
        well_known::CODEC_ID_VORBIS => "ogg",
        well_known::CODEC_ID_AAC => "aac",
        well_known::CODEC_ID_ALAC => "alac",
        _ if is_wave_container => "wav",
        other => {
            return Err(CoreError::AudioParse {
                path: path.to_path_buf(),
                message: format!("unsupported audio codec {other}"),
            });
        }
    };
    Ok(codec.to_string())
}

fn open_lofty_tagged_file(
    path: &Path,
    ext_hint: Option<&str>,
) -> Result<lofty::file::TaggedFile, CoreError> {
    let probe = Probe::open(path).map_err(|err| CoreError::AudioParse {
        path: path.to_path_buf(),
        message: format!("failed to open file for tag probe: {err}"),
    })?;
    let probe = if let Some(ft) = ext_hint.and_then(lofty::file::FileType::from_ext) {
        probe.set_file_type(ft)
    } else {
        probe
            .guess_file_type()
            .map_err(|err| CoreError::AudioParse {
                path: path.to_path_buf(),
                message: format!("failed to detect audio file type: {err}"),
            })?
    };
    probe.read().map_err(|err| CoreError::AudioParse {
        path: path.to_path_buf(),
        message: format!("failed to read tags: {err}"),
    })
}

fn read_embedded_tags(
    path: &Path,
    codec: &str,
    ext_hint: Option<&str>,
) -> Result<EmbeddedTags, CoreError> {
    let tagged_file = match open_lofty_tagged_file(path, ext_hint) {
        Ok(tf) => tf,
        Err(_) if codec == "flac" => return Ok(EmbeddedTags::default()),
        Err(err) => return Err(err),
    };

    let Some(tag) = tagged_file
        .primary_tag()
        .or_else(|| tagged_file.first_tag())
    else {
        return Ok(EmbeddedTags::default());
    };

    let year = tag.date().map(|ts| ts.year.to_string()).or_else(|| {
        tag.get_string(ItemKey::Year)
            .or_else(|| tag.get_string(ItemKey::RecordingDate))
            .and_then(|raw| normalize_opt_tag(Some(raw)))
    });

    let track_number = tag
        .track()
        .map(|n| n.to_string())
        .or_else(|| normalize_opt_tag(tag.get_string(ItemKey::TrackNumber)));

    let disc_number = tag
        .disk()
        .map(|n| n.to_string())
        .or_else(|| normalize_opt_tag(tag.get_string(ItemKey::DiscNumber)));

    let cover_art = select_primary_picture(tag.pictures()).map(picture_to_cover_art);

    Ok(EmbeddedTags {
        title: normalize_opt_tag(tag.title().as_deref()),
        artist: normalize_opt_tag(tag.artist().as_deref()),
        album: normalize_opt_tag(tag.album().as_deref()),
        album_artist: normalize_opt_tag(tag.get_string(ItemKey::AlbumArtist)),
        track_number,
        disc_number,
        year,
        genre: normalize_opt_tag(tag.genre().as_deref()),
        isrc: normalize_opt_tag(tag.get_string(ItemKey::Isrc)),
        cover_art,
    })
}

/// Extracts an embedded **Cover Art** picture from `path` whose SHA-256 matches `expected_hash`.
/// Checks the primary tag's `CoverFront` picture first, then all remaining pictures and tags.
pub fn extract_embedded_cover_art(
    path: &Path,
    expected_hash: &str,
) -> Result<Option<CoverArtData>, CoreError> {
    let tagged_file = open_lofty_tagged_file(path, None)?;
    let primary_type = tagged_file.primary_tag().map(Tag::tag_type);

    if let Some(tag) = tagged_file.primary_tag()
        && let Some(found) = find_matching_picture(tag.pictures(), expected_hash)
    {
        return Ok(Some(found));
    }
    for tag in tagged_file.tags() {
        if primary_type == Some(tag.tag_type()) {
            continue;
        }
        if let Some(found) = find_matching_picture(tag.pictures(), expected_hash) {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

fn find_matching_picture(pictures: &[Picture], expected_hash: &str) -> Option<CoverArtData> {
    let ordered = pictures
        .iter()
        .filter(|p| p.pic_type() == PictureType::CoverFront)
        .chain(
            pictures
                .iter()
                .filter(|p| p.pic_type() != PictureType::CoverFront),
        );
    for pic in ordered {
        let digest = hex::encode(Sha256::digest(pic.data()));
        if digest == expected_hash {
            return Some(CoverArtData {
                art_hash: digest,
                mime_type: picture_mime_type(pic),
                bytes: pic.data().to_vec(),
            });
        }
    }
    None
}

fn picture_to_cover_art(pic: &Picture) -> CoverArtData {
    let bytes = pic.data().to_vec();
    let art_hash = hex::encode(Sha256::digest(&bytes));
    CoverArtData {
        art_hash,
        mime_type: picture_mime_type(pic),
        bytes,
    }
}

fn picture_mime_type(pic: &Picture) -> String {
    pic.mime_type()
        .map(|m| m.as_str().to_string())
        .unwrap_or_else(|| "application/octet-stream".to_string())
}

fn select_primary_picture(pictures: &[Picture]) -> Option<&Picture> {
    pictures
        .iter()
        .find(|p| p.pic_type() == PictureType::CoverFront)
        .or_else(|| pictures.first())
}

fn write_tags_in_file(path: &Path, tags: &EmbeddedTags) -> Result<(), CoreError> {
    let mut tagged_file = open_lofty_tagged_file(path, None)?;

    let primary_type = tagged_file.primary_tag_type();
    if tagged_file.tag(primary_type).is_none() {
        tagged_file.insert_tag(Tag::new(primary_type));
    }

    let tag = tagged_file
        .tag_mut(primary_type)
        .ok_or_else(|| CoreError::AudioParse {
            path: path.to_path_buf(),
            message: "unable to acquire primary tag".to_string(),
        })?;

    apply_opt_str(
        tag,
        normalize_opt_tag(tags.title.as_deref()),
        Tag::set_title,
        Tag::remove_title,
    );
    apply_opt_str(
        tag,
        normalize_opt_tag(tags.artist.as_deref()),
        Tag::set_artist,
        Tag::remove_artist,
    );
    apply_opt_str(
        tag,
        normalize_opt_tag(tags.album.as_deref()),
        Tag::set_album,
        Tag::remove_album,
    );
    apply_opt_str(
        tag,
        normalize_opt_tag(tags.genre.as_deref()),
        Tag::set_genre,
        Tag::remove_genre,
    );

    if let Some(album_artist) = normalize_opt_tag(tags.album_artist.as_deref()) {
        tag.insert_text(ItemKey::AlbumArtist, album_artist);
    } else {
        tag.remove_key(ItemKey::AlbumArtist);
    }

    if let Some(isrc) = normalize_opt_tag(tags.isrc.as_deref()) {
        tag.insert_text(ItemKey::Isrc, isrc);
    } else {
        tag.remove_key(ItemKey::Isrc);
    }

    if let Some(track_str) = normalize_opt_tag(tags.track_number.as_deref()) {
        if let Some(n) = parse_leading_u32(&track_str) {
            tag.set_track(n);
        } else {
            tag.insert_text(ItemKey::TrackNumber, track_str);
        }
    } else {
        tag.remove_track();
    }

    if let Some(disc_str) = normalize_opt_tag(tags.disc_number.as_deref()) {
        if let Some(n) = parse_leading_u32(&disc_str) {
            tag.set_disk(n);
        } else {
            tag.insert_text(ItemKey::DiscNumber, disc_str);
        }
    } else {
        tag.remove_disk();
    }

    if let Some(year_str) = normalize_opt_tag(tags.year.as_deref()) {
        if let Ok(y) = year_str.trim().parse::<u16>() {
            tag.set_date(Timestamp {
                year: y,
                ..Default::default()
            });
            tag.remove_key(ItemKey::Year);
        } else {
            tag.insert_text(ItemKey::RecordingDate, year_str);
        }
    } else {
        tag.remove_date();
        tag.remove_key(ItemKey::Year);
    }

    while !tag.pictures().is_empty() {
        tag.remove_picture(0);
    }
    if let Some(art) = &tags.cover_art {
        let picture = Picture::unchecked(art.bytes.clone())
            .pic_type(PictureType::CoverFront)
            .mime_type(MimeType::from_str(&art.mime_type))
            .build();
        tag.push_picture(picture);
    }

    tagged_file
        .save_to_path(path, WriteOptions::default())
        .map_err(|err| CoreError::AudioParse {
            path: path.to_path_buf(),
            message: format!("failed to write tags: {err}"),
        })?;

    Ok(())
}

fn apply_opt_str(
    tag: &mut Tag,
    val: Option<String>,
    set: fn(&mut Tag, String),
    remove: fn(&mut Tag),
) {
    match val {
        Some(v) => set(tag, v),
        None => remove(tag),
    }
}

fn parse_leading_u32(s: &str) -> Option<u32> {
    s.split('/').next()?.trim().parse::<u32>().ok()
}

fn normalize_opt_tag(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.nfc().collect())
    }
}
