import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';
import { fileURLToPath } from 'node:url';

export default defineConfig({
  publicDir: '../assets/public',
  site: 'https://pbxx.github.io',
  base: '/lancube',
  vite: {
    server: {
      fs: {
        allow: [fileURLToPath(new URL('../', import.meta.url))],
      },
    },
  },
  integrations: [
    starlight({
      title: 'LANCube',
      description:
        'Turn public Minecraft Bedrock servers into LAN games on your network, with no DNS changes required.',
      logo: {
        src: '../assets/images/lancube-only.svg',
        alt: '',
        replacesTitle: true,
      },
      favicon: '/favicon.png',
      // The app uses dark code/status surfaces in both themes.
      expressiveCode: {
        themes: ['starlight-dark', 'starlight-dark'],
        defaultProps: { wrap: true },
      },
      social: [
        {
          icon: 'github',
          label: 'GitHub',
          href: 'https://github.com/pbxx/lancube',
        },
      ],
      editLink: {
        baseUrl: 'https://github.com/pbxx/lancube/edit/main/site/',
      },
      sidebar: [
        {
          label: 'Getting started',
          items: [
            { label: 'Install LANCube', slug: 'getting-started/installation' },
            { label: 'Add and activate a server', slug: 'getting-started/quick-start' },
            { label: 'Network and firewall', slug: 'getting-started/network-and-firewall' },
            { label: 'Troubleshooting', slug: 'getting-started/troubleshooting' },
          ],
        },
      ],
      customCss: ['./src/styles/custom.css'],
      components: {
        Hero: './src/components/Hero.astro',
      },
    }),
  ],
});
