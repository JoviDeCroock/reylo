import type { Route } from 'darjeeling/route';
import { BlogIndex } from '@/components/blog-index';
import { blogUrl, posts } from '@/lib/blog';
import { blogMeta } from '@/lib/blog-meta';
import { ogHash } from '@/lib/blog-og.server';
import { docsTitle, siteUrl } from '@/lib/layout.shared';
import { ogAlt } from '@/lib/og';
import { fetchStars } from '@/lib/stars';

const description = 'What each release of Reylo changed.';

/** Run at build time, when the page is rendered to a file (vite.config.ts): the posts, newest first, and the star count for the bar's GitHub pill. */
export async function loader() {
  return { posts, og: await ogHash(), stars: await fetchStars() };
}

export function meta({ loaderData }: Route.MetaArgs<typeof loader>): Route.MetaDescriptors {
  if (!loaderData) return [];
  return blogMeta({ title: docsTitle('Blog'), description, path: blogUrl, image: `${siteUrl}/opengraph-image.png?${loaderData.og}`, alt: ogAlt, type: 'website' });
}

/** The blog, at /blog: the newest announcement as a card, then the releases (components/blog-index.tsx). */
export default function Blog({ loaderData }: Route.ComponentProps<typeof loader>) {
  return <BlogIndex posts={loaderData.posts} stars={loaderData.stars} />;
}
