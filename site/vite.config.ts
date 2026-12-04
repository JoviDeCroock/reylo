import { readdirSync } from 'node:fs';
import { docsRoutes, ogRoutes, route } from 'darjeeling/routes';
import { darjeeling, frontmatterSchema } from 'darjeeling/vite';
import { defineConfig } from 'vite';
import { compareCards } from './lib/compare-cards.ts';
import { homeExamples } from './lib/home-examples.ts';
import { live } from './lib/live/plugin.ts';
import { playground } from './lib/playground-plugin.ts';
import { mapperDependents } from './lib/remark-mapper.ts';
import { builtPage, rustContentPlugin } from './lib/rust-content.ts';

// The pages are content/docs. Usage and Inference go on in content/sections/ (lib/page-sections.ts),
// so that an edit compiles one section. The blog's posts are content/blog, at /blog/<name>
// (lib/blog.ts): each names its description and its date, and a release's post its tag, whose GitHub
// release it links. The fields reuse the schema's own string type, so the site needs no schema
// library of its own. Exported, so that `collections/server` and `collections/browser` are typed
// from it. The Rust page is built too, unlisted while the docs leave Rust out (lib/rust-content.ts).
const text = frontmatterSchema.shape.title;
export const collections = {
  sections: 'content/sections',
  blog: { dir: 'content/blog', schema: frontmatterSchema.extend({ description: text, date: text.regex(/^\d{4}-\d{2}-\d{2}$/), release: text.optional() }) },
};

// The homepage at /, all docs pages under /docs (index.mdx at /docs, reylo-<name>.mdx at
// /docs/reylo/<name>, migrate-<name>.mdx at /docs/migrate/<name>, every other file at
// /docs/<name>), each page's Markdown at <address>.md, the blog at /blog and each post of
// content/blog at /blog/<name>, the playground (/play), the page a missing address gets, and the
// files beside them, each written to a file in build/client at build time, and the page for a
// missing address to 404.html, which Vercel serves. The Rust page is one too, unlisted while the
// docs leave Rust out (lib/rust-content.ts).
const names = readdirSync('content/docs')
  .filter(builtPage)
  .map((name) => name.slice(0, -'.mdx'.length));
const docPath = (name: string) =>
  name === 'index'
    ? '/docs'
    : name.startsWith('reylo-')
      ? `/docs/reylo/${name.slice('reylo-'.length)}`
      : name.startsWith('migrate-')
        ? `/docs/migrate/${name.slice('migrate-'.length)}`
        : `/docs/${name}`;
// The pages at /docs/<slug>, which the one `docs/:slug` route draws.
const slugPages = names.filter((name) => name !== 'index' && !name.startsWith('reylo-') && !name.startsWith('migrate-')).map(docPath);
// Each docs page's slug, '' for the intro, for the link previews Darjeeling draws (docs.config.ts).
const slugs = names.map((name) => (name === 'index' ? '' : name));
const blogPosts = readdirSync('content/blog')
  .filter((name) => name.endsWith('.mdx'))
  .map((name) => name.slice(0, -'.mdx'.length));

const routes = (command: 'build' | 'serve') => [
  // Reylo's homepage (components/home-landing.tsx), and all docs pages under /docs.
  route('', 'routes/home.tsx'),
  route('docs', 'routes/page.tsx', { id: 'docs' }),
  route('docs/:slug', 'routes/page.tsx', { prerender: slugPages }),
  route('docs/reylo/cli', 'routes/page.tsx', { id: 'docs-reylo-cli' }),
  route('docs/migrate/usage', 'routes/page.tsx', { id: 'docs-migrate-usage' }),
  route('docs/migrate/cli', 'routes/page.tsx', { id: 'docs-migrate-cli' }),
  route('docs/migrate/compare', 'routes/page.tsx', { id: 'docs-migrate-compare' }),
  // Reylo Migrate's landing page stays at /migrate; its docs live under /docs/migrate.
  route('migrate', 'routes/migrate.tsx'),
  // The blog: its list of posts, and each post (content/blog, lib/blog.ts), plus Markdown mirrors.
  route('blog', 'routes/blog.tsx'),
  route('blog/:slug', 'routes/blog-post.tsx', { prerender: blogPosts.map((name) => `/blog/${name}`) }),
  route('blog.md', 'routes/blog-markdown.ts', { id: 'markdown/blog.md' }),
  ...blogPosts.map((name) => `blog/${name}.md`).map((file) => route(file, 'routes/blog-markdown.ts', { id: `markdown/${file}` })),
  ...names.map((name) => `${docPath(name).slice(1)}.md`).map((file) => route(file, 'routes/markdown.ts', { id: `markdown/${file}` })),
  // The playground, full screen (components/play.tsx).
  route('play', 'routes/play.tsx'),
  // Its link preview, the card of the query it opens with (a shared query's card is drawn on request).
  route('play/og.png', 'routes/play-og.tsx'),
  // Its API, as Markdown for an agent.
  route('play/api.md', 'routes/play-api-md.ts'),
  // The local playground (app/routes/playground.tsx), on the dev server only: it needs scratch databases.
  ...(command === 'build' ? [] : [route('playground', 'routes/playground.tsx')]),
  // Darjeeling's page a missing address gets, robots.txt and the manifest, beside the site's own
  // /llms.txt and sitemap; the pages, their Markdown and their link previews are routed here, at
  // their own addresses.
  ...docsRoutes({ page: false, markdown: false, llms: 'routes/llms.ts', sitemap: 'routes/sitemap.ts', og: false }),
  route('opengraph-image.png', 'routes/opengraph-image.tsx'),
  route('migrate/opengraph-image.png', 'routes/migrate-opengraph-image.tsx'),
  // Each docs page's link preview, its title on Darjeeling's card (docs.config.ts), at
  // /og/<slug>.png, and each post's, at /og/blog/<name>.png; the intro keeps the homepage's card.
  ...ogRoutes({ pages: slugs }),
  ...blogPosts.map((name) => route(`og/blog/${name}.png`, 'routes/blog-og.ts', { id: `og/blog/${name}` })),
];

// Darjeeling's plugins (`darjeeling/vite`): the collections, Tailwind 4, the routes, and what keeps
// `vite dev` cheap on a large page (one compile per edit, a small module, a section re-rendered
// alone), and the mapper's own (a section compiled again when a statement it imports from another
// section changes, and only then), and the local playground's endpoint on the dev server
// (lib/playground-plugin.ts), and the live card's files (lib/live/plugin.ts). Every collection takes
// lib/mdx-options.ts, imported inside the options so that only the build loads it (and TypeScript
// with it). `@/` is the site's root. First of all, each file of content/ with its Rust content left
// out while the docs leave Rust out (lib/rust-content.ts).
export default defineConfig(({ command }) => ({
  plugins: [
    rustContentPlugin(),
    ...darjeeling({ mdx: async (environment) => (await import('./lib/mdx-options.ts')).mdxOptions(environment), collections, root: 'app/root.tsx', routes: routes(command) }),
    mapperDependents(),
    playground(),
    live(),
    compareCards(),
    homeExamples(),
  ],
  resolve: {
    alias: {
      '@': import.meta.dirname,
    },
  },
  // The build writes build/ inside the site; a dev server watching it reloaded every page on each build.
  server: { port: 3311, watch: { ignored: ['**/build/**', '**/.share/**'] } },
  // The live card's worker (lib/live/worker.ts) loads PGlite as a chunk of its own, which a module
  // worker can; PGlite finds its files by the URLs it is handed, so Vite leaves it unbundled in dev.
  // PGlite's data file, which its own code and the worker both name, ships as a `.tar`: the CDN
  // compresses a tar (6.3 MB to about 1.1 MB) and leaves `application/octet-stream` as it is.
  worker: {
    format: 'es',
    rollupOptions: { output: { assetFileNames: (asset) => (asset.names?.[0]?.endsWith('.data') ? 'assets/[name]-[hash].tar' : 'assets/[name]-[hash][extname]') } },
  },
  optimizeDeps: { exclude: ['@electric-sql/pglite'] },
}));
