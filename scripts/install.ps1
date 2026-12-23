# Lomus CLI non-interactive installer (Windows PowerShell 5.1+)
#
# Usage:
#   irm https://github.com/Owaisshaikh11/lomus/releases/latest/download/install.ps1 | iex
#
# Safer two-step alternative:
#   Invoke-WebRequest -UseBasicParsing -Uri https://github.com/Owaisshaikh11/lomus/releases/latest/download/install.ps1 -OutFile install.ps1
#   Get-Content install.ps1 | Out-Host; .\install.ps1
#
# Parameters / environment overrides:
#   -InstallDir / LOMUS_INSTALL_DIR          Target directory for lomus.exe (default: %LOCALAPPDATA%\Programs\lomus\bin)
#   -NoModifyPath / LOMUS_NO_MODIFY_PATH=1   Skip updating User PATH
#   LOMUS_INSTALL_BASE_URL                   Override release download base URL (HTTPS required; http:// only for 127.0.0.1/localhost)
#   NO_COLOR                                 Non-empty disables ANSI colors and forces plain single-line output

[CmdletBinding()]
param(
    [string]$InstallDir = '',
    [switch]$NoModifyPath
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
} catch {
    # Hosts running PowerShell 7+ or locked-down policies already enforce TLS 1.2+.
}

$DefaultBaseUrl = 'https://github.com/Owaisshaikh11/lomus/releases/latest/download'
$Tagline = 'Your music, bit-exact across every device.'
$SupportedTarget = 'x86_64-pc-windows-msvc'
$Esc = [char]27

function Test-LocalhostHttp {
    param([string]$Url)
    try {
        $uri = [System.Uri]$Url
    } catch {
        return $false
    }
    return ($uri.Scheme -eq 'http') -and ($uri.Host -eq '127.0.0.1' -or $uri.Host -eq 'localhost')
}

function Assert-SafeUrl {
    param([string]$Url)
    try {
        $uri = [System.Uri]$Url
    } catch {
        throw "Invalid download URL: $Url"
    }
    if ($uri.Scheme -eq 'https') {
        return
    }
    if ($uri.Scheme -eq 'http' -and -not [string]::IsNullOrEmpty($env:LOMUS_INSTALL_BASE_URL) -and (Test-LocalhostHttp $Url)) {
        return
    }
    throw "Refusing insecure URL (HTTPS with TLS 1.2+ is required): $Url"
}

function Invoke-Download {
    param(
        [string]$Url,
        [string]$OutFile,
        [switch]$Optional
    )
    Assert-SafeUrl $Url
    try {
        Invoke-WebRequest -UseBasicParsing -Uri $Url -OutFile $OutFile | Out-Null
        return $true
    } catch {
        if ($Optional) {
            if (Test-Path -LiteralPath $OutFile) {
                Remove-Item -LiteralPath $OutFile -Force -ErrorAction SilentlyContinue
            }
            return $false
        }
        throw "Failed to download ${Url}: $($_.Exception.Message)"
    }
}

function Get-WindowsTarget {
    $arch = $env:PROCESSOR_ARCHITEW6432
    if ([string]::IsNullOrEmpty($arch)) {
        $arch = $env:PROCESSOR_ARCHITECTURE
    }
    if ($arch -eq 'AMD64') {
        return $SupportedTarget
    }
    throw "Unsupported Windows architecture '$arch'. Prebuilt binaries are currently published only for $SupportedTarget."
}

function Test-Utf8Console {
    try {
        return [Console]::OutputEncoding.CodePage -eq 65001
    } catch {
        return $false
    }
}

function Test-ModernTerminal {
    if (-not [string]::IsNullOrEmpty($env:NO_COLOR)) {
        return $false
    }
    if ($env:TERM -eq 'dumb') {
        return $false
    }
    try {
        if ([Console]::IsOutputRedirected) {
            return $false
        }
    } catch {
        return $false
    }
    if (-not (Test-Utf8Console)) {
        return $false
    }
    # Require a known VT-capable terminal session so legacy conhost falls back cleanly.
    $hasModernVt = (
        -not [string]::IsNullOrEmpty($env:WT_SESSION) -or
        -not [string]::IsNullOrEmpty($env:TERM_PROGRAM) -or
        $env:ConEmuANSI -eq 'ON' -or
        -not [string]::IsNullOrEmpty($env:ANSICON) -or
        (-not [string]::IsNullOrEmpty($env:TERM) -and $env:TERM -ne 'dumb')
    )
    return $hasModernVt
}

function Get-TerminalColumns {
    try {
        $w = [Console]::WindowWidth
        if ($w -gt 0) {
            return $w
        }
    } catch {
        # Ignore when stdout has no console window.
    }
    try {
        $w = $Host.UI.RawUI.WindowSize.Width
        if ($w -gt 0) {
            return $w
        }
    } catch {
        # Ignore when host does not expose RawUI sizing.
    }
    return 0
}

function Get-ColorPalette {
    param([bool]$UseColor)
    if (-not $UseColor) {
        return @{
            c0 = ''; c1 = ''; c2 = ''; cr = ''
            accent = ''; ok = ''; warn = ''; err = ''; dim = ''
        }
    }
    $useTrueColor = (
        -not [string]::IsNullOrEmpty($env:WT_SESSION) -or
        $env:COLORTERM -eq 'truecolor' -or
        $env:COLORTERM -eq '24bit'
    )
    if ($useTrueColor) {
        # Braun Nocturne palette (DESIGN.md)
        return @{
            c0 = "${Esc}[38;2;62;123;255m"
            c1 = "${Esc}[38;2;94;168;255m"
            c2 = "${Esc}[38;2;110;123;242m"
            cr = "${Esc}[0m"
            accent = "${Esc}[38;2;94;168;255m"
            ok = "${Esc}[38;2;78;154;101m"
            warn = "${Esc}[38;2;224;165;38m"
            err = "${Esc}[38;2;201;79;79m"
            dim = "${Esc}[38;2;110;119;135m"
        }
    }
    # 16-color ANSI fallback (theme.rs slots)
    return @{
        c0 = "${Esc}[34m"
        c1 = "${Esc}[94m"
        c2 = "${Esc}[36m"
        cr = "${Esc}[0m"
        accent = "${Esc}[94m"
        ok = "${Esc}[32m"
        warn = "${Esc}[33m"
        err = "${Esc}[31m"
        dim = "${Esc}[2m"
    }
}

function Write-MediumWordmark {
    param([hashtable]$Palette)
    $c0 = $Palette.c0
    $c1 = $Palette.c1
    $c2 = $Palette.c2
    $cr = $Palette.cr
    # >>> wordmark:medium:begin
    Write-Host " ${c0}⡄${c1}⡄${c2}⡄${cr}                                                            "
    Write-Host " ${c0}⡇${c1}⡇${c2}⡇${cr}                                                            "
    Write-Host " ${c0}⡇${c1}⡇${c2}⡇${cr}         ${c0}⣀⠤⠤⠤⢤⡀${cr}      ${c0}⣀⠤⠤⠤⠤⣀${cr} ${c0}⢀⡠⠤⠤⠤⣀${cr}     ${c0}⢠${c1}⢠${c2}⢠${cr}     ${c2}⢠${c1}⢠${c0}⢠${cr}   ${c2}⣀⠤⠤⠤⣀${cr}  "
    Write-Host " ${c0}⡇${c1}⡇${c2}⡇${cr}       ${c0}⡠${c1}⢪${c2}⢔⡩⠭⠭⣑${c1}⢮⡳${c0}⡀${cr}  ${c0}⢠${c1}⢎⠕${c2}⡪⠭⠭⣕${c1}⢮${c0}⡷${c1}⡡${c2}⢚⠭⠭⢍⡲${c1}⡕${c0}⣄${cr}   ${c0}⢸${c1}⢸${c2}⢸${cr}     ${c2}⢸${c1}⢸${c0}⢸${cr} ${c2}⢠⢊${c1}⢔⡪⠭⢝⡒${cr}  "
    Write-Host " ${c0}⡇${c1}⡇${c2}⡇${cr}      ${c0}⢰${c1}⢡${c2}⢣⠋${cr}   ${c2}⠈⢣${c1}⢱${c0}⢹${cr}  ${c0}⡎${c1}⡎${c2}⡜${cr}    ${c2}⢫${c1}⢻${c2}⢱⠁${cr}   ${c2}⢱${c1}⢸${c0}⠸⡀${cr}  ${c0}⢸${c1}⢸${c2}⢸${cr}     ${c2}⢸${c1}⢸${c0}⢸${cr} ${c2}⠸⡸${c1}⣜${c0}⠤⣀${cr}    "
    Write-Host " ${c0}⡇${c1}⡇${c2}⡇${cr}      ${c0}⢸${c1}⢸${c2}⢸${cr}     ${c2}⢨⢂${c1}⢇${c0}⠇${cr} ${c0}⡇${c1}⡇${c2}⡇${cr}    ${c2}⢸${c1}⢸${c0}⢸${cr}    ${c2}⢸${c1}⢸${cr} ${c0}⡇${cr}  ${c0}⢸${c1}⢸${c2}⢸${cr}     ${c2}⢸${c1}⢸${c0}⢸${cr}  ${c2}⠙⠪⣕⡢${c1}⢝${c0}⠢⡀${cr} "
    Write-Host " ${c0}⡇${c1}⡇${c2}⡇${cr}      ${c0}⠘${c1}⡜${c2}⣌⢆${cr}   ${c2}⢀⠜${c1}⡜${c0}⡸${cr}  ${c0}⡇${c1}⡇${c2}⡇${cr}    ${c2}⢸${c1}⢸${c0}⢸${cr}    ${c2}⢸${c1}⢸${cr} ${c0}⡇${cr}  ${c0}⠸${c1}⡘${c2}⡜⢄${cr}   ${c2}⢀⠜${c1}⡜${c0}⡸${cr}  ${c2}⣀${cr}  ${c2}⠉⡆${c1}⡣${c0}⡱${cr} "
    Write-Host " ${c0}⡇${c1}⣇${c2}⣓⣒⣒⣒⣒⣒⡂${cr} ${c0}⠘${c1}⢮⡓${c2}⠭⢕⡩⠵${c1}⣊${c0}⠜⠁${cr}  ${c0}⡇${c1}⡇${c2}⡇${cr}    ${c2}⢸${c1}⢸${c0}⢸${cr}    ${c2}⢸${c1}⢸${cr} ${c0}⡇${cr}   ${c0}⠑${c1}⢌⠢${c2}⢕⣒⣒⠥${c1}⢊${c0}⠔⠁${cr} ${c0}⢀${c1}⡲${c2}⠭⠭⠭${c1}⢒⡵${c0}⠃${cr} "
    Write-Host " ${c0}⠓⠒⠒⠒⠒⠒⠒⠒⠂${cr}   ${c0}⠈⠉⠒⠊⠉${cr}     ${c0}⠃${c1}⠃${c2}⠃${cr}    ${c2}⠘${c1}⠘${c0}⠘${cr}    ${c2}⠘${c1}⠘${cr} ${c0}⠃${cr}     ${c0}⠉⠒⠒⠒⠊⠁${cr}    ${c0}⠈⠉⠉⠉⠁${cr}   "
    # <<< wordmark:medium:end
}

function Write-CompactWordmark {
    param([hashtable]$Palette)
    $c0 = $Palette.c0
    $c1 = $Palette.c1
    $cr = $Palette.cr
    # >>> wordmark:compact:begin
    Write-Host "${c0}⢠${c1}⢠${cr}                                              "
    Write-Host "${c0}⢸${c1}⢸${cr}       ${c0}⢀⣀⠤⢄⣀${cr}     ${c0}⣀⡠⠤⣀${cr}  ${c0}⣀⠤⢄⣀${cr}   ${c0}⢠${c1}⢠${cr}     ${c1}⡄${c0}⡄${cr}  ${c1}⣀⣀⣀${cr}  "
    Write-Host "${c0}⢸${c1}⢸${cr}      ${c0}⡴${c1}⡩⠒⠉⠙⠲⡕${c0}⣄${cr} ${c0}⢀${c1}⢞⠕⠊⠉⠲⣵⣮⠖⠉⠙⠢⡱${c0}⡀${cr} ${c0}⢸${c1}⢸${cr}     ${c1}⡇${c0}⡇${cr} ${c1}⡎⡕${c0}⠒⠒${c1}⠁${cr} "
    Write-Host "${c0}⢸${c1}⢸${cr}     ${c0}⢰${c1}⢱⠁${cr}    ${c1}⢸${c0}⢸${cr} ${c0}⢸${c1}⢸${cr}    ${c1}⢹${c0}⢱${cr}    ${c1}⡇${c0}⡇${cr} ${c0}⢸${c1}⢸${cr}     ${c1}⡇${c0}⡇${cr} ${c1}⠑⠭⣒${c0}⠤⡀${cr} "
    Write-Host "${c0}⢸${c1}⢸${cr}      ${c0}⢧${c1}⡣⣀${cr} ${c1}⢀⣠⢎${c0}⠎${cr} ${c0}⢸${c1}⢸${cr}    ${c1}⢸${c0}⢸${cr}    ${c1}⡇${c0}⡇${cr} ${c0}⠘${c1}⣜⢆⡀${cr} ${c1}⢀⡰⣣${c0}⠃${cr} ${c1}⢄⣀⣀⠵${c0}⡸${cr} "
    Write-Host "${c0}⠸${c1}⠬⠭⠭⠭⠭⠭⠅${cr} ${c0}⠉⠒${c1}⠫⠕${c0}⠒⠁${cr}  ${c0}⠸${c1}⠸${cr}    ${c1}⠸${c0}⠸${cr}    ${c1}⠇${c0}⠇${cr}  ${c0}⠈⠓${c1}⠭⠭⠭${c0}⠚⠁${cr} ${c0}⠈⠑⠒⠒⠉${cr}  "
    # <<< wordmark:compact:end
}

function Write-Banner {
    param(
        [string]$Version,
        [string]$BannerMode,
        [bool]$UseUtf8,
        [hashtable]$Palette
    )
    $cr = $Palette.cr
    if ($BannerMode -eq 'medium') {
        Write-Host ''
        Write-MediumWordmark -Palette $Palette
        Write-Host ''
        Write-Host " $($Palette.accent)Lomus v$Version$cr $($Palette.dim)— $Tagline$cr"
        Write-Host ''
    } elseif ($BannerMode -eq 'compact') {
        Write-Host ''
        Write-CompactWordmark -Palette $Palette
        Write-Host ''
        Write-Host "$($Palette.accent)Lomus v$Version$cr $($Palette.dim)— $Tagline$cr"
        Write-Host ''
    } elseif ($UseUtf8) {
        Write-Host "◆ Lomus v$Version — $Tagline"
    } else {
        Write-Host "* Lomus v$Version - $Tagline"
    }
}

function Write-Status {
    param(
        [ValidateSet('step', 'ok', 'warn', 'err')]
        [string]$Kind,
        [string]$Label,
        [string]$Detail,
        [bool]$UseUtf8,
        [hashtable]$Palette
    )
    $cr = $Palette.cr
    if ($UseUtf8) {
        switch ($Kind) {
            'step' { $marker = "$($Palette.accent)▸$cr" }
            'ok'   { $marker = "$($Palette.ok)●$cr" }
            'warn' { $marker = "$($Palette.warn)▲$cr" }
            'err'  { $marker = "$($Palette.err)✗$cr" }
        }
    } else {
        switch ($Kind) {
            'step' { $marker = '[>]' }
            'ok'   { $marker = '[+]' }
            'warn' { $marker = '[!]' }
            'err'  { $marker = '[x]' }
        }
    }
    $padded = $Label.PadRight(10)
    Write-Host "$marker $padded $Detail"
}

function Update-UserPath {
    param(
        [string]$DirToAdd,
        [bool]$SkipModify,
        [bool]$UseUtf8,
        [hashtable]$Palette
    )
    $normalizedTarget = $DirToAdd.TrimEnd('\')
    $envKey = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
    try {
        $rawUserPath = ''
        if ($null -ne $envKey) {
            $val = $envKey.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
            if ($null -ne $val) {
                $rawUserPath = [string]$val
            }
        }
        $userEntries = @($rawUserPath -split ';' | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
        $alreadyInUserPath = $false
        foreach ($entry in $userEntries) {
            $expandedEntry = [Environment]::ExpandEnvironmentVariables($entry).TrimEnd('\')
            if ($expandedEntry -ieq $normalizedTarget) {
                $alreadyInUserPath = $true
                break
            }
        }

        if ($alreadyInUserPath) {
            $sessionHas = $false
            foreach ($entry in ($env:PATH -split ';')) {
                if ($entry.TrimEnd('\') -ieq $normalizedTarget) {
                    $sessionHas = $true
                    break
                }
            }
            if (-not $sessionHas) {
                $env:PATH = "$DirToAdd;$env:PATH"
                Write-Status -Kind warn -Label 'PATH' -Detail "$DirToAdd is already in User PATH (reopen terminal for other sessions)" -UseUtf8 $UseUtf8 -Palette $Palette
            }
            return
        }

        if ($SkipModify) {
            Write-Status -Kind warn -Label 'PATH' -Detail "$DirToAdd is not on User PATH (skipped edit: -NoModifyPath / LOMUS_NO_MODIFY_PATH=1)" -UseUtf8 $UseUtf8 -Palette $Palette
            return
        }

        $updatedEntries = @($userEntries + $DirToAdd)
        $newUserPath = $updatedEntries -join ';'
        if ($null -ne $envKey) {
            $envKey.SetValue('Path', $newUserPath, [Microsoft.Win32.RegistryValueKind]::ExpandString)
        } else {
            [Environment]::SetEnvironmentVariable('Path', $newUserPath, 'User')
        }
        $env:PATH = "$DirToAdd;$env:PATH"
        Write-Status -Kind warn -Label 'PATH' -Detail "added $DirToAdd to User PATH (restart existing terminals to pick it up)" -UseUtf8 $UseUtf8 -Palette $Palette
    } finally {
        if ($null -ne $envKey) {
            $envKey.Dispose()
        }
    }
}

$useUtf8 = Test-Utf8Console
$useColor = $false
$bannerMode = 'plain'
if (Test-ModernTerminal) {
    $cols = Get-TerminalColumns
    if ($cols -ge 68) {
        $useColor = $true
        $bannerMode = 'medium'
    } elseif ($cols -ge 50) {
        $useColor = $true
        $bannerMode = 'compact'
    }
}
$palette = Get-ColorPalette -UseColor $useColor

$baseUrl = if (-not [string]::IsNullOrEmpty($env:LOMUS_INSTALL_BASE_URL)) {
    $env:LOMUS_INSTALL_BASE_URL.TrimEnd('/')
} else {
    $DefaultBaseUrl
}

$resolvedInstallDir = if (-not [string]::IsNullOrEmpty($InstallDir)) {
    $InstallDir
} elseif (-not [string]::IsNullOrEmpty($env:LOMUS_INSTALL_DIR)) {
    $env:LOMUS_INSTALL_DIR
} else {
    if ([string]::IsNullOrEmpty($env:LOCALAPPDATA)) {
        throw 'LOCALAPPDATA is unset; specify -InstallDir or LOMUS_INSTALL_DIR explicitly.'
    }
    Join-Path $env:LOCALAPPDATA 'Programs\lomus\bin'
}

$skipModifyPath = $NoModifyPath.IsPresent -or ($env:LOMUS_NO_MODIFY_PATH -eq '1')
$target = Get-WindowsTarget

$tempDir = Join-Path ([System.IO.Path]::GetTempPath()) ("lomus-install-" + [System.Guid]::NewGuid().ToString('N'))
$stagedBin = ''
New-Item -ItemType Directory -Path $tempDir -Force | Out-Null

try {
    $manifestPath = Join-Path $tempDir 'release-manifest.json'
    $sumsPath = Join-Path $tempDir 'SHA256SUMS.txt'

    Invoke-Download -Url "$baseUrl/release-manifest.json" -OutFile $manifestPath | Out-Null
    $manifest = Get-Content -LiteralPath $manifestPath -Raw -Encoding UTF8 | ConvertFrom-Json

    if ($null -eq $manifest -or $null -eq $manifest.PSObject.Properties['version'] -or $null -eq $manifest.PSObject.Properties['assets'] -or $null -eq $manifest.assets) {
        throw 'release-manifest.json is missing required fields.'
    }
    $version = [string]$manifest.version
    if ($version -notmatch '^\d+\.\d+\.\d+$') {
        throw "Invalid version in release-manifest.json: $version"
    }
    $assetProp = $manifest.assets.PSObject.Properties[$target]
    if ($null -eq $assetProp -or $null -eq $assetProp.Value) {
        throw "release-manifest.json does not contain an asset for target '$target'."
    }
    $asset = $assetProp.Value
    if ($null -eq $asset.PSObject.Properties['filename'] -or $null -eq $asset.PSObject.Properties['sha256']) {
        throw "release-manifest.json asset entry for '$target' is missing filename or sha256."
    }
    $archiveName = [string]$asset.filename
    $expectedSha = ([string]$asset.sha256).ToLowerInvariant()

    if ($archiveName -ne "lomus-v$version-$target.zip") {
        throw "Unexpected archive filename '$archiveName' for version $version and target $target."
    }
    if ($expectedSha -notmatch '^[0-9a-f]{64}$') {
        throw "Invalid SHA-256 digest in release-manifest.json for $archiveName."
    }

    Write-Banner -Version $version -BannerMode $bannerMode -UseUtf8 $useUtf8 -Palette $palette
    Write-Status -Kind step -Label 'Platform' -Detail $target -UseUtf8 $useUtf8 -Palette $palette
    Write-Status -Kind step -Label 'Download' -Detail $archiveName -UseUtf8 $useUtf8 -Palette $palette

    $archivePath = Join-Path $tempDir $archiveName
    Invoke-Download -Url "$baseUrl/$archiveName" -OutFile $archivePath | Out-Null

    $actualSha = (Get-FileHash -LiteralPath $archivePath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actualSha -ne $expectedSha) {
        throw "SHA-256 mismatch for $archiveName (expected $expectedSha, got $actualSha). Aborting without installing."
    }

    if (Invoke-Download -Url "$baseUrl/SHA256SUMS.txt" -OutFile $sumsPath -Optional) {
        $sumsSha = ''
        foreach ($line in (Get-Content -LiteralPath $sumsPath -Encoding UTF8)) {
            $parts = $line.Trim() -split '\s+', 2
            if ($parts.Count -eq 2 -and $parts[1].Trim() -eq $archiveName) {
                $sumsSha = $parts[0].ToLowerInvariant()
                break
            }
        }
        if ([string]::IsNullOrEmpty($sumsSha)) {
            throw "SHA256SUMS.txt does not list $archiveName."
        }
        if ($sumsSha -ne $expectedSha) {
            throw "SHA256SUMS.txt disagrees with release-manifest.json for $archiveName (manifest $expectedSha, SHA256SUMS.txt $sumsSha)."
        }
        Write-Status -Kind ok -Label 'Verified' -Detail 'SHA-256 matched manifest & SHA256SUMS.txt' -UseUtf8 $useUtf8 -Palette $palette
    } else {
        Write-Status -Kind ok -Label 'Verified' -Detail 'SHA-256 matched release-manifest.json' -UseUtf8 $useUtf8 -Palette $palette
    }

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [System.IO.Compression.ZipFile]::OpenRead($archivePath)
    try {
        foreach ($entry in $zip.Entries) {
            $entryName = $entry.FullName -replace '\\', '/'
            if ($entryName.StartsWith('/') -or $entryName -match '^[A-Za-z]:' -or $entryName -match '(^|/)\.\.(/|$)') {
                throw "Refusing to extract archive with unsafe path entry: $($entry.FullName)"
            }
        }
    } finally {
        $zip.Dispose()
    }

    $extractDir = Join-Path $tempDir 'extract'
    Expand-Archive -LiteralPath $archivePath -DestinationPath $extractDir -Force

    $extractedBin = Join-Path $extractDir 'lomus.exe'
    if (-not (Test-Path -LiteralPath $extractedBin -PathType Leaf)) {
        throw "Archive $archiveName did not contain 'lomus.exe' at its root."
    }

    $reportedVersion = (& $extractedBin --version 2>$null | Out-String).Trim()
    if ($LASTEXITCODE -ne 0) {
        throw "Smoke check failed: '$extractedBin --version' exited with code $LASTEXITCODE."
    }
    $expectedVersion = "lomus $version"
    if ($reportedVersion -ne $expectedVersion) {
        throw "Smoke check failed: expected '$expectedVersion' from '--version', got '$reportedVersion'."
    }

    New-Item -ItemType Directory -Path $resolvedInstallDir -Force | Out-Null
    $stagedBin = Join-Path $resolvedInstallDir (".lomus.exe.tmp." + [System.Guid]::NewGuid().ToString('N'))
    Copy-Item -LiteralPath $extractedBin -Destination $stagedBin -Force
    $destBin = Join-Path $resolvedInstallDir 'lomus.exe'
    Move-Item -LiteralPath $stagedBin -Destination $destBin -Force
    $stagedBin = ''

    Write-Status -Kind ok -Label 'Installed' -Detail $destBin -UseUtf8 $useUtf8 -Palette $palette
    Update-UserPath -DirToAdd $resolvedInstallDir -SkipModify $skipModifyPath -UseUtf8 $useUtf8 -Palette $palette
    Write-Host ''
    Write-Host 'Next: run `lomus` to set up your first Device.'
} finally {
    if (-not [string]::IsNullOrEmpty($stagedBin) -and (Test-Path -LiteralPath $stagedBin)) {
        Remove-Item -LiteralPath $stagedBin -Force -ErrorAction SilentlyContinue
    }
    if (Test-Path -LiteralPath $tempDir) {
        Remove-Item -LiteralPath $tempDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}
