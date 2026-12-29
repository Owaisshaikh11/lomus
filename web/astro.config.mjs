import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';
import tailwindcss from '@tailwindcss/vite';

export default defineConfig({
  output: 'static',
  site: 'https://lomus.dev',
  vite: {
    plugins: [tailwindcss()],
  },
  integrations: [
    starlight({
      title: 'Lomus',
      description: 'Your music, bit-exact across every device.',
      customCss: ['./src/styles/starlight.css'],
      sidebar: [
        {
          label: 'Documentation',
          items: [{ label: 'Overview', slug: 'docs' }],
        },
      ],
    }),
  ],
});
