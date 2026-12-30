import { defineConfig, fontProviders } from 'astro/config';
import starlight from '@astrojs/starlight';
import tailwindcss from '@tailwindcss/vite';

export default defineConfig({
  output: 'static',
  site: 'https://lomus.dev',
  fonts: [
    {
      provider: fontProviders.google(),
      name: 'Funnel Display',
      cssVariable: '--font-display-src',
      weights: [500, 700],
      styles: ['normal'],
      subsets: ['latin'],
      display: 'swap',
      fallbacks: ['system-ui', '-apple-system', 'sans-serif'],
    },
    {
      provider: fontProviders.google(),
      name: 'Funnel Sans',
      cssVariable: '--font-sans-src',
      weights: ['400 700'],
      styles: ['normal'],
      subsets: ['latin'],
      display: 'swap',
      fallbacks: ['system-ui', '-apple-system', 'sans-serif'],
    },
    {
      provider: fontProviders.google(),
      name: 'Geist Mono',
      cssVariable: '--font-mono-src',
      weights: [400, 500],
      styles: ['normal'],
      subsets: ['latin'],
      display: 'swap',
      fallbacks: ['ui-monospace', 'SFMono-Regular', 'monospace'],
    },
    {
      provider: fontProviders.google(),
      name: 'Geist Pixel',
      cssVariable: '--font-pixel-src',
      weights: [400],
      styles: ['normal'],
      subsets: ['latin'],
      display: 'swap',
      fallbacks: ['ui-monospace', 'monospace'],
    },
  ],
  vite: {
    plugins: [tailwindcss()],
  },
  integrations: [
    starlight({
      title: 'Lomus',
      description: 'Your music, bit-exact across every device.',
      favicon: '/brand/1a-pinch-l.svg',
      customCss: ['./src/styles/starlight.css'],
      expressiveCode: {
        minSyntaxHighlightingColorContrast: 5.5,
      },
      components: {
        Head: './src/components/docs/DocsHead.astro',
        Header: './src/components/docs/DocsHeader.astro',
        Footer: './src/components/docs/DocsFooter.astro',
      },
      sidebar: [
        {
          label: 'Documentation',
          items: [{ label: 'Overview', slug: 'docs' }],
        },
      ],
    }),
  ],
});
