// The how-to guide (docs/guide/*.md), bundled into the UI at build time so
// Help works offline and always matches the version of the app.

const files = import.meta.glob('../../../docs/guide/*.md', { query: '?raw', import: 'default', eager: true }) as Record<string, string>;

export interface GuidePage {
  /** File name, such as `03-editor.md`; links between pages use it. */
  file: string;
  title: string;
  markdown: string;
  sections: GuideSection[];
}

/** A part of a page under one heading, as plain text for searching. */
export interface GuideSection {
  heading: string;
  /** Anchor id of the heading; empty for the text before the first heading. */
  anchor: string;
  text: string;
}

/** The same anchor ids GitHub gives headings, so `page.md#some-heading` links work. */
export function slug(heading: string): string {
  return heading
    .toLowerCase()
    .trim()
    .replace(/[^\p{L}\p{N}\s_-]/gu, '')
    .replace(/\s/g, '-');
}

/** Markdown to plain text, good enough to search and quote from. */
export function plain(md: string): string {
  return md
    .replace(/```[^\n]*\n/g, '')
    .replace(/```/g, '')
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/[*_`>|]/g, ' ')
    .replace(/^\s*[-:| ]+$/gm, ' ')
    .replace(/\s+/g, ' ')
    .trim();
}

function parse(file: string, markdown: string): GuidePage {
  const lines = markdown.split('\n');
  let title = file.replace(/\.md$/, '');
  const sections: GuideSection[] = [];
  let cur: { heading: string; anchor: string; body: string[] } = { heading: '', anchor: '', body: [] };
  let fence = false;
  const flush = () => {
    const text = plain(cur.body.join('\n'));
    if (cur.heading || text) sections.push({ heading: cur.heading, anchor: cur.anchor, text });
  };
  for (const line of lines) {
    if (line.startsWith('```')) fence = !fence;
    const m = !fence && /^(#{1,4})\s+(.*)$/.exec(line);
    if (m) {
      const heading = m[2].trim();
      if (m[1].length === 1) {
        title = heading;
        cur.heading = heading;
        cur.anchor = '';
        continue;
      }
      flush();
      cur = { heading, anchor: slug(heading), body: [] };
    } else {
      cur.body.push(line);
    }
  }
  flush();
  return { file, title, markdown, sections };
}

/** Every page, the contents page (README.md) first, then in file order. */
export const GUIDE: GuidePage[] = Object.entries(files)
  .map(([path, md]) => parse(path.split('/').pop()!, md))
  .sort((a, b) => (a.file === 'README.md' ? -1 : b.file === 'README.md' ? 1 : a.file.localeCompare(b.file)));

export const pageByFile = (file: string) => GUIDE.find((p) => p.file === file);

export interface SearchHit {
  page: GuidePage;
  section: GuideSection;
  /** Plain text around the first match. */
  snippet: string;
  score: number;
  /** Whether the section has every word of the search. */
  all: boolean;
}

/** The words of a search, lower case. */
export function terms(query: string): string[] {
  return query.toLowerCase().split(/\s+/).filter((t) => t.length > 0);
}

/** Sections that contain the words of the query: those with all of them first. */
export function search(query: string, limit = 50): SearchHit[] {
  const words = terms(query);
  if (!words.length) return [];
  const hits: SearchHit[] = [];
  for (const page of GUIDE) {
    for (const section of page.sections) {
      const heading = section.heading.toLowerCase();
      const text = section.text.toLowerCase();
      const title = page.title.toLowerCase();
      const found = words.filter((w) => heading.includes(w) || text.includes(w) || title.includes(w));
      if (!found.length) continue;
      // Sections with every word come first, then those with most of them.
      let score = found.length * 100;
      for (const w of found) {
        if (heading.includes(w)) score += 10;
        if (title.includes(w)) score += 4;
        score += Math.min(text.split(w).length - 1, 5);
      }
      if (text.includes(query.toLowerCase().trim())) score += 5;
      hits.push({ page, section, snippet: snippet(section.text, found), score, all: found.length === words.length });
    }
  }
  return hits.sort((a, b) => b.score - a.score).slice(0, limit);
}

function snippet(text: string, words: string[], width = 160): string {
  const lower = text.toLowerCase();
  const at = Math.min(...words.map((w) => lower.indexOf(w)).filter((i) => i >= 0), text.length);
  const start = Math.max(0, at - 50);
  const end = Math.min(text.length, start + width);
  return (start > 0 ? '…' : '') + text.slice(start, end).trim() + (end < text.length ? '…' : '');
}
