import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';

export default defineConfig({
  publicDir: '../assets/public',
  site: 'https://pbxx.github.io',
  base: '/mcprism',
  integrations: [
    starlight({
      title: 'MCPrism',
      description:
        'Turn public Minecraft Bedrock servers into LAN games on your network, with no DNS changes required.',
      logo: {
        src: '../assets/images/mcprism-only.png',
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
          href: 'https://github.com/pbxx/mcprism',
        },
      ],
      editLink: {
        baseUrl: 'https://github.com/pbxx/mcprism/edit/main/site/',
      },
      sidebar: [
        {
          label: 'Getting started',
          items: [
            { label: 'Install MCPrism', slug: 'getting-started/installation' },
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
