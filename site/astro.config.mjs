import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';

export default defineConfig({
  site: 'https://docs.vimanam.dev',
  integrations: [
    starlight({
      title: 'Vimanam',
      routeMiddleware: './src/route-middleware.ts',
      description:
        'Turn OpenAPI, Protocol Buffers, and GraphQL contracts into token-budgeted Markdown, agent Skill trees, and deterministic breaking-change diffs.',
      favicon: '/favicon.svg',
      logo: {
        src: './src/assets/vimanam-mark.svg',
        alt: 'Vimanam',
      },
      head: [
        { tag: 'link', attrs: { rel: 'describedby', href: '/llms.txt' } },
        {
          tag: 'link',
          attrs: {
            rel: 'preconnect',
            href: 'https://fonts.googleapis.com',
          },
        },
        {
          tag: 'link',
          attrs: {
            rel: 'preconnect',
            href: 'https://fonts.gstatic.com',
            crossorigin: '',
          },
        },
        {
          tag: 'link',
          attrs: {
            rel: 'stylesheet',
            href: 'https://fonts.googleapis.com/css2?family=JetBrains+Mono:wght@400;500;600&family=Schibsted+Grotesk:ital,wght@0,400..800;1,400..700&display=swap',
          },
        },
        {
          tag: 'meta',
          attrs: {
            property: 'og:type',
            content: 'website',
          },
        },
      ],
      customCss: ['./src/styles/custom.css'],
      social: [
        {
          icon: 'github',
          label: 'GitHub',
          href: 'https://github.com/noemaforge/vimanam',
        },
      ],
      editLink: {
        baseUrl: 'https://github.com/noemaforge/vimanam/edit/main/site/',
      },
      expressiveCode: {
        themes: ['github-dark-default', 'github-light-default'],
        styleOverrides: {
          borderRadius: '0.5rem',
          codeFontFamily:
            "'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace",
        },
      },
      sidebar: [
        {
          label: 'Start here',
          items: [
            { label: 'Quickstart', slug: 'quickstart' },
            { label: 'Installation & completions', slug: 'installation' },
          ],
        },
        {
          label: 'LLM context & docs',
          items: [
            { label: 'Token budgets & selection', slug: 'llm-context' },
            { label: 'Split trees & Skill mode', slug: 'split-and-skills' },
          ],
        },
        {
          label: 'Input formats',
          items: [
            { label: 'OpenAPI & Swagger', slug: 'openapi' },
            { label: 'Protocol Buffers & gRPC', slug: 'protobuf' },
            { label: 'GraphQL SDL & introspection', slug: 'graphql' },
          ],
        },
        {
          label: 'Diffing & automation',
          items: [
            { label: 'Contract diff & Git refs', slug: 'diff' },
            { label: 'History timeline', slug: 'history' },
            { label: 'Neutral JSON contract v2', slug: 'json-contracts' },
            { label: 'CI pipelines & Rust library', slug: 'ci-and-library' },
          ],
        },
        {
          label: 'Formal verification with Lean',
          items: [{ label: 'Vimanam ❤️ Lean', slug: 'vimanam-hearts-lean' }],
        },
        {
          label: 'Reference',
          items: [{ label: 'CLI reference', slug: 'cli-reference' }],
        },
        {
          label: 'Release notes',
          collapsed: true,
          items: [{ autogenerate: { directory: 'release-notes' } }],
        },
        {
          label: 'Benchmarks',
          items: [
            { label: 'Overview & methodology', slug: 'benchmarks' },
            { label: 'v2.9 labelled accuracy', slug: 'benchmarks/v2-9-labelled-accuracy' },
            { label: 'v2.8 render and context', slug: 'benchmarks/v2-8' },
            { label: 'v2.8 vs v2.7.1 upgrade', slug: 'benchmarks/v2-8-vs-v2-7-1' },
            { label: 'v2.8 vs external tools', slug: 'benchmarks/v2-8-external-tools' },
            { label: 'v2.7.1 render and context', slug: 'benchmarks/v2-7-1' },
            { label: 'v2.7.1 vs v2.7.0 upgrade', slug: 'benchmarks/v2-7-1-vs-v2-7' },
            { label: 'v2.7.1 vs external tools', slug: 'benchmarks/v2-7-1-external-tools' },
            { label: 'v2.7 render and context', slug: 'benchmarks/v2-7' },
            { label: 'v2.7 vs v2.6 upgrade', slug: 'benchmarks/v2-7-vs-v2-6' },
            { label: 'v2.7 vs external tools', slug: 'benchmarks/v2-7-external-tools' },
            { label: 'v2.6 render and context', slug: 'benchmarks/v2-6' },
            { label: 'v2.6 vs v2.5 upgrade', slug: 'benchmarks/v2-6-vs-v2-5' },
            { label: 'v2.6 vs external tools', slug: 'benchmarks/v2-6-external-tools' },
            { label: 'v2.5 standalone & descriptions', slug: 'benchmarks/v2-5' },
            { label: 'v2.5 vs v2.4 upgrade', slug: 'benchmarks/v2-5-vs-v2-4' },
            { label: 'v2.5 vs external tools', slug: 'benchmarks/v2-5-external-tools' },
            { label: 'v2.4 standalone & LLM eval', slug: 'benchmarks/v2-4' },
            { label: 'v2.4 vs v2.3 upgrade', slug: 'benchmarks/v2-4-vs-v2-3' },
            { label: 'v2.4 vs external tools', slug: 'benchmarks/v2-4-external-tools' },
            { label: 'v2.3 standalone & LLM eval', slug: 'benchmarks/v2-3' },
            { label: 'v2.3 vs v2.2 upgrade', slug: 'benchmarks/v2-3-vs-v2-2' },
            { label: 'v2.3 vs external tools', slug: 'benchmarks/v2-3-external-tools' },
            { label: 'v2.2 standalone & LLM eval', slug: 'benchmarks/v2-2' },
            { label: 'v2.2 vs v2.1 upgrade', slug: 'benchmarks/v2-2-vs-v2-1' },
            { label: 'v2.2 vs external tools', slug: 'benchmarks/external-tools' },
          ],
        },
      ],
    }),
  ],
});
