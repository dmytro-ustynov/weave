import { useContext, useRef, useState, type FocusEvent, type InputHTMLAttributes, type KeyboardEvent, type TextareaHTMLAttributes } from 'react';
import { NamesContext, type NameInfo } from './names';

type Props = { multiline?: boolean; rows?: number; value: string; onValueChange: (v: string) => void } & Omit<
  InputHTMLAttributes<HTMLInputElement> & TextareaHTMLAttributes<HTMLTextAreaElement>,
  'value' | 'onChange'
>;

const KIND_LABEL: Record<NameInfo['kind'], string> = { input: 'input', variable: 'variable', step: 'set by a step', builtin: 'built-in' };

/** How `name` is written in a template: inputs as `inputs.x`, the rest bare. */
const insertText = (n: NameInfo) => (n.kind === 'input' ? `inputs.${n.name}` : n.name);

/**
 * A text field that opens a list of variables, inputs and built-ins after
 * `{{` is typed. Arrow keys move, Enter or Tab inserts, Escape closes.
 */
export function TemplateInput({ multiline, rows, value, onValueChange, ...rest }: Props) {
  const names = useContext(NamesContext);
  const ref = useRef<HTMLInputElement & HTMLTextAreaElement>(null);
  const [query, setQuery] = useState<{ start: number; text: string } | null>(null);
  const [active, setActive] = useState(0);

  const options = query
    ? names
        .filter((n) => insertText(n).toLowerCase().includes(query.text.toLowerCase()))
        .sort((a, b) => Number(insertText(b).startsWith(query.text)) - Number(insertText(a).startsWith(query.text)))
        .slice(0, 12)
    : [];

  const look = (text: string, caret: number) => {
    const m = /\{\{\s*([\w.]*)$/.exec(text.slice(0, caret));
    setQuery(m ? { start: caret - m[1].length, text: m[1] } : null);
    setActive(0);
  };

  const pick = (n: NameInfo) => {
    const el = ref.current;
    if (!el || !query) return;
    const caret = el.selectionStart ?? value.length;
    const after = value.slice(caret);
    const close = /^\s*\}\}/.test(after) ? '' : '}}';
    const next = value.slice(0, query.start) + insertText(n) + close + after;
    onValueChange(next);
    setQuery(null);
    const pos = query.start + insertText(n).length + 2;
    requestAnimationFrame(() => {
      el.focus();
      el.setSelectionRange(pos, pos);
    });
  };

  const onKeyDown = (e: KeyboardEvent) => {
    if (!options.length) return;
    if (e.key === 'ArrowDown') setActive((a) => (a + 1) % options.length);
    else if (e.key === 'ArrowUp') setActive((a) => (a - 1 + options.length) % options.length);
    else if (e.key === 'Enter' || e.key === 'Tab') pick(options[active]);
    else if (e.key === 'Escape') setQuery(null);
    else return;
    e.preventDefault();
  };

  const common = {
    ...rest,
    ref,
    value,
    onKeyDown,
    onChange: (e: { target: { value: string; selectionStart: number | null } }) => {
      onValueChange(e.target.value);
      look(e.target.value, e.target.selectionStart ?? e.target.value.length);
    },
    onBlur: (e: FocusEvent<HTMLInputElement & HTMLTextAreaElement>) => {
      // Let a click on the list land first.
      setTimeout(() => setQuery(null), 150);
      rest.onBlur?.(e);
    },
  };

  return (
    <div className="template-input">
      {multiline ? <textarea rows={rows ?? 4} {...common} /> : <input {...common} />}
      {options.length > 0 && (
        <ul className="name-picker" role="listbox">
          {options.map((n, i) => (
            <li
              key={n.kind + n.name}
              role="option"
              aria-selected={i === active}
              className={i === active ? 'on' : ''}
              onMouseDown={(e) => {
                e.preventDefault();
                pick(n);
              }}
              title={n.help}
            >
              <span className="mono">{insertText(n)}</span>
              <span className="muted">{KIND_LABEL[n.kind]}</span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
