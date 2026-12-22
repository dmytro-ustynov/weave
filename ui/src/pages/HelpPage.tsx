import { useEffect, useMemo, useRef, useState } from 'react';
import { marked } from 'marked';
import { GUIDE, pageByFile, search, slug, terms } from '../help/guide';

const LAST_KEY = 'weave-help-page';

/** Where Help opens: a page of the guide and, optionally, a heading on it. */
export interface HelpTarget {
  file: string;
  anchor?: string;
}

/** Wrap each search word in the rendered page in <mark>. */
function highlight(root: HTMLElement, words: string[]) {
  if (!words.length) return;
  const re = new RegExp(`(${words.map((w) => w.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')).join('|')})`, 'gi');
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  const nodes: Text[] = [];
  for (let n = walker.nextNode(); n; n = walker.nextNode()) {
    if (re.test(n.nodeValue ?? '')) nodes.push(n as Text);
    re.lastIndex = 0;
  }
  for (const node of nodes) {
    const parts = (node.nodeValue ?? '').split(re);
    const frag = document.createDocumentFragment();
    parts.forEach((part, i) => {
      if (!part) return;
      if (i % 2) {
        const m = document.createElement('mark');
        m.textContent = part;
        frag.appendChild(m);
      } else {
        frag.appendChild(document.createTextNode(part));
      }
    });
    node.replaceWith(frag);
  }
}

/** The how-to guide, readable inside the app, with search across every page. */
export function HelpPage({ target }: { target?: HelpTarget | null }) {
  const [file, setFile] = useState(() => {
    const last = localStorage.getItem(LAST_KEY);
    return last && pageByFile(last) ? last : GUIDE[0]?.file ?? '';
  });
  const [anchor, setAnchor] = useState<string | undefined>();
  const [query, setQuery] = useState('');
  const [marks, setMarks] = useState<string[]>([]);
  const body = useRef<HTMLDivElement>(null);
  const searchBox = useRef<HTMLInputElement>(null);
  const page = pageByFile(file) ?? GUIDE[0];
  const hits = useMemo(() => search(query), [query]);
  const index = GUIDE.findIndex((p) => p.file === page?.file);

  const open = (f: string, a?: string, words: string[] = []) => {
    if (!pageByFile(f)) return;
    localStorage.setItem(LAST_KEY, f);
    setFile(f);
    setAnchor(a);
    setMarks(words);
  };

  useEffect(() => {
    if (target) open(target.file, target.anchor);
  }, [target]);

  // Render the page, give headings ids, mark search words and scroll.
  useEffect(() => {
    const el = body.current;
    if (!el || !page) return;
    el.innerHTML = marked.parse(page.markdown, { async: false, gfm: true });
    el.querySelectorAll('h1, h2, h3, h4').forEach((h) => {
      h.id = slug(h.textContent ?? '');
    });
    highlight(el, marks);
    const to = (anchor && el.querySelector(`[id="${CSS.escape(anchor)}"]`)) || (marks.length ? el.querySelector('mark') : null);
    if (to) to.scrollIntoView({ block: anchor ? 'start' : 'center' });
    else el.parentElement?.scrollTo(0, 0);
  }, [page, anchor, marks]);

  // Ctrl/Cmd+F and "/" go to the search box while Help is open.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const typing = e.target instanceof HTMLElement && /^(INPUT|TEXTAREA|SELECT)$/.test(e.target.tagName);
      if (((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'f') || (e.key === '/' && !typing)) {
        e.preventDefault();
        searchBox.current?.focus();
        searchBox.current?.select();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  /** Links between guide pages open here; others in the browser. */
  const onClick = (e: React.MouseEvent) => {
    const a = (e.target as HTMLElement).closest('a');
    const href = a?.getAttribute('href');
    if (!a || !href) return;
    if (/^[a-z]+:/i.test(href)) {
      a.target = '_blank';
      a.rel = 'noopener noreferrer';
      return;
    }
    e.preventDefault();
    const [path, hash] = href.split('#');
    if (!path) {
      const to = body.current?.querySelector(`[id="${CSS.escape(hash ?? '')}"]`);
      to?.scrollIntoView({ block: 'start' });
      return;
    }
    open(path.split('/').pop() ?? path, hash);
  };

  if (!page) return <div className="page">The guide is not part of this build.</div>;

  return (
    <div className="page help">
      <aside className="help-side">
        <input
          ref={searchBox}
          className="help-search"
          type="search"
          placeholder="Search the guide…"
          value={query}
          autoFocus
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && hits[0]) open(hits[0].page.file, hits[0].section.anchor || undefined, terms(query));
            if (e.key === 'Escape') {
              setQuery('');
              setMarks([]);
            }
          }}
        />
        {query.trim() ? (
          <div className="help-hits">
            <div className="hint">
              {!hits.length ? 'Nothing found. Try other or shorter words.' : hits[0].all ? `${hits.length === 50 ? '50+' : hits.length} found` : 'No section has every word. Closest:'}
            </div>
            {hits.map((h) => (
              <button
                key={`${h.page.file}#${h.section.anchor}`}
                className={`help-hit ${h.page.file === page.file && h.section.anchor === (anchor ?? '') ? 'on' : ''}`}
                onClick={() => open(h.page.file, h.section.anchor || undefined, terms(query))}
              >
                <span className="help-hit-title">{h.section.heading && h.section.heading !== h.page.title ? h.section.heading : h.page.title}</span>
                {h.section.heading && h.section.heading !== h.page.title && <span className="help-hit-page">{h.page.title}</span>}
                <span className="help-hit-text">{h.snippet}</span>
              </button>
            ))}
          </div>
        ) : (
          <div className="help-toc">
            {GUIDE.map((p) => (
              <button key={p.file} className={`nav-item ${p.file === page.file ? 'on' : ''}`} onClick={() => open(p.file)}>
                {p.file === 'README.md' ? 'Contents' : p.title}
              </button>
            ))}
          </div>
        )}
      </aside>
      <div className="help-main">
        <article className="help-body" ref={body} onClick={onClick} />
        <div className="help-pager">
          {index > 0 ? <button onClick={() => open(GUIDE[index - 1].file)}>← {GUIDE[index - 1].file === 'README.md' ? 'Contents' : GUIDE[index - 1].title}</button> : <span />}
          {index < GUIDE.length - 1 && <button onClick={() => open(GUIDE[index + 1].file)}>{GUIDE[index + 1].title} →</button>}
        </div>
      </div>
    </div>
  );
}
