import { useMemo, useState } from 'react';
import type { StepType } from '../types';

/** Drag-and-drop payload type for a step dragged from the list onto the graph. */
export const STEP_DRAG = 'application/x-weave-step';

const FOLD_KEY = 'weave.palette.closed';

const FAMILY_NAMES: Record<string, string> = {
  browser: 'Browser',
  input: 'Mouse and keyboard',
  page: 'Page',
  net: 'Network',
  data: 'Data',
  flow: 'Flow',
  ext: 'Scripts and programs',
  captcha: 'Captcha',
  otp: 'One-time codes',
};

function loadClosed(): Set<string> {
  try {
    return new Set(JSON.parse(localStorage.getItem(FOLD_KEY) ?? '[]') as string[]);
  } catch {
    return new Set();
  }
}

/**
 * The step list: groups that fold, a search box, and a preview of the
 * clicked step. Double click or drag onto the graph adds the step.
 */
export function StepPalette({ catalogue, onAdd }: { catalogue: StepType[]; onAdd: (type: string) => void }) {
  const [closed, setClosed] = useState(loadClosed);
  const [query, setQuery] = useState('');
  const [picked, setPicked] = useState<string | null>(null);
  const families = useMemo(() => Array.from(new Set(catalogue.map((d) => d.type.split('.')[0]))), [catalogue]);

  const q = query.trim().toLowerCase();
  const matches = (d: StepType) => !q || d.type.toLowerCase().includes(q) || (d.summary ?? '').toLowerCase().includes(q);
  const toggle = (f: string) => {
    const next = new Set(closed);
    if (next.has(f)) next.delete(f);
    else next.add(f);
    setClosed(next);
    localStorage.setItem(FOLD_KEY, JSON.stringify([...next]));
  };
  const allOpen = families.every((f) => !closed.has(f));
  const setAll = (open: boolean) => {
    const next = new Set(open ? [] : families);
    setClosed(next);
    localStorage.setItem(FOLD_KEY, JSON.stringify([...next]));
  };
  const def = catalogue.find((d) => d.type === picked);

  return (
    <aside className="palette">
      <div className="palette-top">
        <h3>Steps</h3>
        <button className="link" onClick={() => setAll(!allOpen)} title={allOpen ? 'Fold every group' : 'Unfold every group'}>
          {allOpen ? 'fold all' : 'unfold all'}
        </button>
      </div>
      <input className="palette-search" type="search" placeholder="Search steps" value={query} onChange={(e) => setQuery(e.target.value)} />
      <div className="palette-list">
        {families.map((f) => {
          const items = catalogue.filter((d) => d.type.startsWith(f + '.') && matches(d));
          if (!items.length) return null;
          const open = q ? true : !closed.has(f);
          return (
            <div key={f} className="family">
              <button className={`family-name fam-${f}`} onClick={() => toggle(f)} aria-expanded={open}>
                <span className="fold">{open ? '▾' : '▸'}</span>
                {FAMILY_NAMES[f] ?? f}
                <span className="count">{items.length}</span>
              </button>
              {open &&
                items.map((d) => (
                  <button
                    key={d.type}
                    className={`palette-item ${picked === d.type ? 'on' : ''}`}
                    draggable
                    onDragStart={(e) => {
                      e.dataTransfer.setData(STEP_DRAG, d.type);
                      e.dataTransfer.effectAllowed = 'copy';
                    }}
                    onClick={() => setPicked(d.type)}
                    onDoubleClick={() => onAdd(d.type)}
                    title="Click for details, double click or drag to add"
                  >
                    {d.type.slice(f.length + 1)}
                  </button>
                ))}
            </div>
          );
        })}
        {q && !catalogue.some(matches) && <p className="muted">No step matches.</p>}
      </div>
      {def && <StepPreview def={def} onAdd={() => onAdd(def.type)} onClose={() => setPicked(null)} />}
    </aside>
  );
}

function StepPreview({ def, onAdd, onClose }: { def: StepType; onAdd: () => void; onClose: () => void }) {
  const params = [...(def.params ?? def.requiredParams.map((name) => ({ name, required: true, help: '' })))].sort(
    (a, b) => Number(b.required) - Number(a.required),
  );
  return (
    <div className="step-preview">
      <div className="step-preview-head">
        <b className="mono">{def.type}</b>
        <button className="close-x" onClick={onClose} title="Close">
          ×
        </button>
      </div>
      {def.summary && <p>{def.summary}</p>}
      {params.length > 0 ? (
        <dl className="step-params">
          {params.map((p) => (
            <div key={p.name}>
              <dt className="mono">
                {p.name}
                {p.required && <span className="req" title="Required">*</span>}
              </dt>
              <dd>{p.help}</dd>
            </div>
          ))}
        </dl>
      ) : (
        <p className="muted">No settings.</p>
      )}
      {def.branches.length > 0 && (
        <p className="muted">
          Extra exits: <code>{def.branches.join(', ')}</code>
        </p>
      )}
      {def.terminal && <p className="muted">Ends the job; nothing follows it.</p>}
      <button className="primary" onClick={onAdd}>
        Add to graph
      </button>
      <p className="muted hint">Tip: double click a step or drag it onto the graph.</p>
    </div>
  );
}
