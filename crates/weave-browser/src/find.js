// Weave element finder. Called with `this` = a document (the page's, or an
// iframe's) as `function (spec, mode)`. Leaves nothing behind in the page.
//
// spec = { any: [{kind, value, name?, exact?}], nth, visible, highlight? }
// mode "find" returns the element or null; "count" returns, for each entry
// of `any`, how many elements it matches (and outlines them with
// `highlight`); "describe", called on an element, returns a target for it
// in scenario-file form (frames left out).
function (spec, mode) {
  const doc = this && this.nodeType === 9 ? this : (this && this.ownerDocument) || document;
  const win = doc.defaultView || window;
  const norm = (s) => String(s == null ? '' : s).replace(/\s+/g, ' ').trim();
  const textMatch = (have, want, exact) => {
    have = norm(have);
    want = norm(want);
    if (!want) return false;
    return exact ? have === want : have.toLowerCase().includes(want.toLowerCase());
  };

  const isVisible = (el) => {
    if (!el.isConnected) return false;
    const r = el.getBoundingClientRect();
    if (r.width === 0 && r.height === 0) return false;
    const st = win.getComputedStyle(el);
    return st.visibility !== 'hidden' && st.display !== 'none' && st.opacity !== '0';
  };

  // The document plus every open shadow root inside it, in document order.
  let rootsCache = null;
  const allRoots = () => {
    if (rootsCache) return rootsCache;
    const out = [doc];
    for (let i = 0; i < out.length; i++) {
      for (const el of out[i].querySelectorAll('*')) if (el.shadowRoot) out.push(el.shadowRoot);
    }
    return (rootsCache = out);
  };
  const allElements = () => allRoots().flatMap((r) => [...r.querySelectorAll('*')]);

  const byCss = (sel) => {
    const parts = sel.split(/\s*>>>\s*/);
    if (parts.length > 1) {
      // `host >>> inner`: step into each host's shadow root.
      let scopes = [doc];
      for (let i = 0; i < parts.length; i++) {
        const found = scopes.flatMap((s) => [...s.querySelectorAll(parts[i])]);
        if (i === parts.length - 1) return found;
        scopes = found.map((el) => el.shadowRoot).filter(Boolean);
      }
      return [];
    }
    const light = [...doc.querySelectorAll(sel)];
    if (light.length) return light;
    return allRoots().slice(1).flatMap((r) => [...r.querySelectorAll(sel)]);
  };

  const byXPath = (x) => {
    const res = doc.evaluate(x, doc, null, win.XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null);
    const out = [];
    for (let i = 0; i < res.snapshotLength; i++) {
      let n = res.snapshotItem(i);
      if (n && n.nodeType !== 1) n = n.parentElement;
      if (n && !out.includes(n)) out.push(n);
    }
    return out;
  };

  const SKIP = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEMPLATE', 'HEAD', 'TITLE', 'META', 'LINK']);
  const ownText = (el) => {
    if (el instanceof win.HTMLInputElement && ['button', 'submit', 'reset'].includes(el.type)) return el.value;
    return el.innerText !== undefined ? el.innerText : el.textContent;
  };
  const byText = (want, exact) => {
    const hits = allElements().filter((el) => !SKIP.has(el.tagName) && textMatch(ownText(el), want, exact));
    // Keep the innermost elements: drop any that contains another hit.
    return hits.filter((el) => !hits.some((o) => o !== el && el.contains(o)));
  };

  // Implied ARIA roles for common elements.
  const impliedRole = (el) => {
    const tag = el.tagName.toLowerCase();
    const type = (el.getAttribute('type') || '').toLowerCase();
    switch (tag) {
      case 'button': return 'button';
      case 'a': case 'area': return el.hasAttribute('href') ? 'link' : null;
      case 'input':
        if (['button', 'submit', 'reset', 'image'].includes(type)) return 'button';
        if (type === 'checkbox') return 'checkbox';
        if (type === 'radio') return 'radio';
        if (type === 'range') return 'slider';
        if (type === 'number') return 'spinbutton';
        if (type === 'search') return el.hasAttribute('list') ? 'combobox' : 'searchbox';
        if (['', 'text', 'email', 'tel', 'url', 'password'].includes(type)) return el.hasAttribute('list') ? 'combobox' : 'textbox';
        return null;
      case 'textarea': return 'textbox';
      case 'select': return el.multiple || el.size > 1 ? 'listbox' : 'combobox';
      case 'option': return 'option';
      case 'img': return el.getAttribute('alt') === '' ? 'presentation' : 'img';
      case 'h1': case 'h2': case 'h3': case 'h4': case 'h5': case 'h6': return 'heading';
      case 'ul': case 'ol': return 'list';
      case 'li': return 'listitem';
      case 'nav': return 'navigation';
      case 'main': return 'main';
      case 'form': return 'form';
      case 'dialog': return 'dialog';
      case 'table': return 'table';
      case 'tr': return 'row';
      case 'td': return 'cell';
      case 'th': return 'columnheader';
      default:
        return el.isContentEditable && el.getAttribute('contenteditable') !== null ? 'textbox' : null;
    }
  };
  const roleOf = (el) => (el.getAttribute('role') || '').trim().split(/\s+/)[0].toLowerCase() || impliedRole(el);

  const labelsOf = (el) => {
    const out = [];
    const lb = el.getAttribute('aria-labelledby');
    if (lb) {
      const root = el.getRootNode();
      out.push(lb.split(/\s+/).map((id) => (root.getElementById ? root.getElementById(id) : doc.getElementById(id))).filter(Boolean).map((n) => n.textContent).join(' '));
    }
    if (el.getAttribute('aria-label')) out.push(el.getAttribute('aria-label'));
    if (el.labels) for (const l of el.labels) out.push(l.innerText || l.textContent);
    return out;
  };
  const accessibleName = (el) => {
    const labels = labelsOf(el).map(norm).filter(Boolean);
    if (labels.length) return labels[0];
    if (el.getAttribute('alt')) return el.getAttribute('alt');
    const tag = el.tagName;
    if (tag === 'INPUT' && ['button', 'submit', 'reset'].includes(el.type)) return el.value || el.type;
    if (['INPUT', 'TEXTAREA', 'SELECT'].includes(tag)) return el.getAttribute('placeholder') || el.getAttribute('title') || '';
    return norm(el.innerText || el.textContent) || el.getAttribute('title') || '';
  };
  const byRole = (role, name, exact) => allElements().filter((el) => {
    if (roleOf(el) !== role) return false;
    return name == null || name === '' || textMatch(accessibleName(el), name, exact);
  });

  const byLabel = (want, exact) => allElements().filter((el) => {
    if (!/^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName) && !el.isContentEditable && !el.getAttribute('role')) return false;
    if (el.tagName === 'INPUT' && el.type === 'hidden') return false;
    return labelsOf(el).some((l) => textMatch(l, want, exact)) ||
      textMatch(el.getAttribute('placeholder'), want, exact);
  });

  const matches = (loc) => {
    let els;
    switch (loc.kind) {
      case 'css': els = byCss(loc.value); break;
      case 'xpath': els = byXPath(loc.value); break;
      case 'text': els = byText(loc.value, loc.exact); break;
      case 'role': els = byRole(loc.value, loc.name, loc.exact); break;
      case 'label': els = byLabel(loc.value, loc.exact); break;
      default: throw new Error('unknown target kind ' + loc.kind);
    }
    const onlyVisible = spec.visible == null ? !['css', 'xpath'].includes(loc.kind) : spec.visible;
    return onlyVisible ? els.filter(isVisible) : els;
  };

  // ---- describe: a robust target for one element ----------------------
  const esc = (v) => (win.CSS && win.CSS.escape ? win.CSS.escape(v) : String(v).replace(/[^\w-]/g, '\\$&'));
  // Ids like "ember123" or "a8f3c9e1" change between visits; skip them.
  const stableId = (id) => id && !/\d{3,}|^[0-9a-f]{8,}$/i.test(id) && id.length < 40;
  const uniqueIn = (root, sel) => {
    try { return root.querySelectorAll(sel).length === 1; } catch (e) { return false; }
  };
  // CSS within the element's own tree (document or shadow root).
  const localCss = (el, root) => {
    const tag = el.tagName.toLowerCase();
    if (stableId(el.id) && uniqueIn(root, `#${esc(el.id)}`)) return { sel: `#${esc(el.id)}`, stable: true };
    for (const attr of ['data-testid', 'data-test', 'data-qa', 'name', 'aria-label', 'placeholder', 'title', 'alt']) {
      const v = el.getAttribute(attr);
      if (v && v.length < 80) {
        const sel = `${tag}[${attr}="${v.replace(/"/g, '\\"')}"]`;
        if (uniqueIn(root, sel)) return { sel, stable: true };
      }
    }
    if (tag === 'a') {
      const href = el.getAttribute('href');
      if (href && !href.startsWith('javascript:') && href.length < 120) {
        const sel = `a[href="${href.replace(/"/g, '\\"')}"]`;
        if (uniqueIn(root, sel)) return { sel, stable: true };
      }
    }
    if ((tag === 'button' || el.type === 'submit') && el.form) {
      const f = localCss(el.form, root);
      const sel = f && f.stable && `${f.sel} ${tag}[type="${el.type}"]`;
      if (sel && uniqueIn(root, sel)) return { sel, stable: true };
    }
    // A path from the nearest ancestor with a stable id.
    const parts = [];
    let node = el;
    while (node && node.nodeType === 1 && node !== doc.documentElement) {
      const t = node.tagName.toLowerCase();
      if (node !== el && stableId(node.id) && uniqueIn(root, `#${esc(node.id)}`)) {
        parts.unshift(`#${esc(node.id)}`);
        break;
      }
      const parent = node.parentElement;
      const same = parent ? [...parent.children].filter((c) => c.tagName === node.tagName) : [];
      parts.unshift(same.length > 1 ? `${t}:nth-of-type(${same.indexOf(node) + 1})` : t);
      node = parent;
    }
    return { sel: parts.join(' > '), stable: false };
  };
  const cssFor = (el) => {
    const root = el.getRootNode();
    const own = localCss(el, root);
    if (root && root.host) {
      const host = cssFor(root.host);
      return { sel: `${host.sel} >>> ${own.sel}`, stable: host.stable && own.stable };
    }
    return own;
  };
  const describe = (el) => {
    spec = { any: [], nth: 0, visible: null };
    const isEl = (loc) => {
      try { const m = matches(loc); return m.length === 1 && m[0] === el; } catch (e) { return false; }
    };
    const css = cssFor(el);
    const out = [];
    if (css.stable) out.push(css.sel);
    const field = /^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName);
    if (field) {
      const l = labelsOf(el).map(norm).find((x) => x && x.length <= 60) || norm(el.getAttribute('placeholder'));
      if (l && isEl({ kind: 'label', value: l, exact: true })) out.push({ label: l, exact: true });
    }
    const role = roleOf(el);
    const name = norm(accessibleName(el));
    if (role && name && name.length <= 60 && !field &&
        isEl({ kind: 'role', value: role, name, exact: true })) out.push({ role, name, exact: true });
    const text = norm(ownText(el));
    if (text && text.length <= 50 && !field && !out.some((o) => o.role) &&
        isEl({ kind: 'text', value: text, exact: true })) out.push({ text, exact: true });
    if (!css.stable) out.push(css.sel);
    const any = out.slice(0, 3);
    return any.length === 1 ? any[0] : { any };
  };

  if (mode === 'count') {
    const found = spec.any.map((loc) => {
      try { return matches(loc); } catch (e) { return null; }
    });
    if (spec.highlight) {
      // Outline what the target would act on: the first entry that matches;
      // the element `nth` picks in red, the other matches in amber.
      const els = found.find((f) => f && f.length) || [];
      const pick = els[spec.nth < 0 ? els.length + spec.nth : spec.nth];
      const boxes = els.slice(0, 50).map((el) => {
        const r = el.getBoundingClientRect();
        const b = doc.createElement('div');
        b.style.cssText = `position:fixed;left:${r.left - 3}px;top:${r.top - 3}px;width:${r.width + 2}px;height:${r.height + 2}px;` +
          `border:2px solid ${el === pick ? '#e5484d' : '#f5a623'};border-radius:3px;pointer-events:none;z-index:2147483647;` +
          `box-shadow:0 0 0 9999px ${el === pick ? 'rgba(0,0,0,.08)' : 'transparent'}`;
        doc.documentElement.appendChild(b);
        return b;
      });
      if (pick) pick.scrollIntoView({ block: 'center', inline: 'center' });
      win.setTimeout(() => boxes.forEach((b) => b.remove()), 2500);
    }
    return found.map((f) => (f ? f.length : -1));
  }
  if (mode === 'describe') return describe(this);
  for (const loc of spec.any) {
    const els = matches(loc);
    if (!els.length) continue;
    const i = spec.nth < 0 ? els.length + spec.nth : spec.nth;
    return els[i] || null;
  }
  return null;
}
