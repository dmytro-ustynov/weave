import { useEffect, useState } from 'react';
import { EDGE_FIELDS, type Json, type Scenario, type Step, type StepType } from '../types';
import { TARGET_PARAMS, TargetActions } from './TargetTools';
import { TemplateInput } from './TemplateInput';

/** The "Log" heading with its (?): the help opens below the heading, full width, so the heading never moves. */
function LogHeading() {
  const [open, setOpen] = useState(false);
  return (
    <>
      <h4 className="with-help">
        Log
        <button type="button" className={open ? 'help-q on' : 'help-q'} title="How the log works" aria-expanded={open} onClick={() => setOpen(!open)}>
          ?
        </button>
      </h4>
      {open && (
        <div className="help-box">
          <p>
            <b>Log</b> writes a line to the run log after this step succeeds. <b>Log on error</b> writes one when it fails, before the
            run follows <code>onError</code>. Lines show under the step in the run view and debugger.
          </p>
          <p>
            Use <code>{'{{name}}'}</code> for a variable or input, the same as in params: <code>{'{{title}}'}</code>,{' '}
            <code>{'{{inputs.email}}'}</code>, <code>{'{{user.name}}'}</code>. On error, <code>{'{{lastError}}'}</code> holds the error.
          </p>
          <p>
            If any <code>{'{{name}}'}</code> is missing or empty, the whole line is skipped. Add <code>?</code> to make one optional:{' '}
            <code>{'{{page?}}'}</code> is left blank and the line is still written.
          </p>
          <p>
            Start the line with <code>warn:</code> to log it as a warning. A log line never fails the step, and secrets are masked.
          </p>
          <p className="mono small">Got {'{{title}}'} for {'{{inputs.email}}'}, page {'{{page?}}'}</p>
        </div>
      )}
    </>
  );
}

/** Show strings as-is, everything else as JSON. */
function show(v: Json | undefined): string {
  if (v === undefined) return '';
  return typeof v === 'string' ? v : JSON.stringify(v);
}

/** Objects, arrays, numbers and booleans are typed as JSON; anything else is a string. */
function parse(text: string): Json {
  const t = text.trim();
  if (/^[[{]/.test(t) || /^-?\d+(\.\d+)?$/.test(t) || t === 'true' || t === 'false' || t === 'null') {
    try {
      return JSON.parse(t);
    } catch {
      /* keep as string */
    }
  }
  return text;
}

function ParamField({ name, value, required, onChange, onRemove }: {
  name: string;
  value: Json | undefined;
  required: boolean;
  onChange: (v: Json) => void;
  onRemove?: () => void;
}) {
  const [text, setText] = useState(show(value));
  useEffect(() => setText(show(value)), [value]);
  const multiline = name === 'script' || text.length > 60;
  const props = {
    value: text,
    onValueChange: setText,
    onBlur: () => onChange(parse(text)),
    placeholder: TARGET_PARAMS.has(name) ? '#css, xpath=//a, {"text": "Sign in"}, {"role": "button", "name": "Save"}' : 'type {{ for a variable',
  };
  return (
    <label className="field">
      <span>
        {name}
        {required && <b className="req">*</b>}
        {onRemove && (
          <button className="link" onClick={onRemove} title="Remove param">
            remove
          </button>
        )}
      </span>
      <TemplateInput multiline={multiline} {...props} />
      {TARGET_PARAMS.has(name) && (
        <TargetActions
          value={parse(text)}
          onPicked={(t) => {
            setText(show(t));
            onChange(t);
          }}
        />
      )}
    </label>
  );
}

export function StepInspector({ step, scenario, catalogue, onChange, onRename, onDelete, onSetStart, onEditScript }: {
  step: Step;
  scenario: Scenario;
  catalogue: StepType[];
  onChange: (s: Step) => void;
  onRename: (to: string) => void;
  onDelete: () => void;
  onSetStart: () => void;
  /** Opens the script file named in `params.file` next to the graph. */
  onEditScript?: (file: string) => void;
}) {
  const [id, setId] = useState(step.id);
  const [newParam, setNewParam] = useState('');
  useEffect(() => setId(step.id), [step.id]);
  const def = catalogue.find((d) => d.type === step.type);
  const params = step.params ?? {};
  const keys = Array.from(new Set([...(def?.requiredParams ?? []), ...Object.keys(params)]));
  const others = scenario.steps.map((s) => s.id).filter((x) => x !== step.id);
  const setParam = (k: string, v: Json) => onChange({ ...step, params: { ...params, [k]: v } });
  const removeParam = (k: string) => {
    const p = { ...params };
    delete p[k];
    onChange({ ...step, params: p });
  };

  return (
    <div className="inspector">
      <h3>Step</h3>
      <label className="field">
        <span>id</span>
        <input
          value={id}
          onChange={(e) => setId(e.target.value)}
          onBlur={() => id && id !== step.id && !others.includes(id) && onRename(id)}
        />
      </label>
      <label className="field">
        <span>type</span>
        <select value={step.type} onChange={(e) => onChange({ ...step, type: e.target.value })}>
          {!def && <option value={step.type}>{step.type} (unknown)</option>}
          {catalogue.map((d) => (
            <option key={d.type} value={d.type}>
              {d.type}
            </option>
          ))}
        </select>
      </label>
      <h4>Params</h4>
      {typeof params.file === 'string' && params.file && !params.file.includes('{{') && onEditScript && (
        <button className="edit-script" onClick={() => onEditScript(params.file as string)}>
          Edit script {String(params.file).split('/').pop()}
        </button>
      )}
      {keys.map((k) => (
        <ParamField
          key={`${step.id}-${k}`}
          name={k}
          value={params[k]}
          required={def?.requiredParams.includes(k) ?? false}
          onChange={(v) => setParam(k, v)}
          onRemove={def?.requiredParams.includes(k) ? undefined : () => removeParam(k)}
        />
      ))}
      <div className="row">
        <input placeholder="add param…" value={newParam} onChange={(e) => setNewParam(e.target.value)} />
        <button disabled={!newParam || newParam in params} onClick={() => (setParam(newParam, ''), setNewParam(''))}>
          Add
        </button>
      </div>
      <h4>Edges</h4>
      {EDGE_FIELDS.map((f) => (
        <label className="field inline" key={f}>
          <span>{f}</span>
          <select
            value={step[f] ?? ''}
            onChange={(e) => {
              const s = { ...step };
              if (e.target.value) s[f] = e.target.value;
              else delete s[f];
              onChange(s);
            }}
          >
            <option value="">—</option>
            {others.map((o) => (
              <option key={o}>{o}</option>
            ))}
          </select>
        </label>
      ))}
      <LogHeading />
      <label className="field">
        <span>log</span>
        <TemplateInput
          placeholder="e.g. Got {{title}} for {{inputs.email}}"
          value={step.log ?? ''}
          onValueChange={(v) => onChange({ ...step, log: v || undefined })}
        />
      </label>
      <label className="field">
        <span>log on error</span>
        <TemplateInput
          placeholder="e.g. Failed on {{url}}: {{lastError}}"
          value={step.logError ?? ''}
          onValueChange={(v) => onChange({ ...step, logError: v || undefined })}
        />
      </label>
      <label className="field">
        <span>timeout (ms)</span>
        <input
          type="number"
          value={step.timeoutMs ?? ''}
          onChange={(e) => {
            const s = { ...step };
            if (e.target.value) s.timeoutMs = Number(e.target.value);
            else delete s.timeoutMs;
            onChange(s);
          }}
        />
      </label>
      <label className="field">
        <span>note</span>
        <textarea rows={2} value={step.note ?? ''} onChange={(e) => onChange({ ...step, note: e.target.value || undefined })} />
      </label>
      <div className="row">
        <button onClick={onSetStart} disabled={scenario.start === step.id}>
          Set as start
        </button>
        <button className="danger" onClick={onDelete}>
          Delete step
        </button>
      </div>
    </div>
  );
}

export function ScenarioInspector({ scenario, onChange, onOpenVariables }: { scenario: Scenario; onChange: (s: Scenario) => void; onOpenVariables: () => void }) {
  const [outputsText, setOutputsText] = useState((scenario.outputs ?? []).join('\n'));
  useEffect(() => setOutputsText((scenario.outputs ?? []).join('\n')), [scenario.outputs]);
  const nInputs = Object.keys(scenario.inputs ?? {}).length;
  const nVars = Object.keys(scenario.variables ?? {}).length;
  return (
    <div className="inspector">
      <h3>Scenario</h3>
      <label className="field">
        <span>title</span>
        <input value={scenario.name} onChange={(e) => onChange({ ...scenario, name: e.target.value })} />
      </label>
      <label className="field">
        <span>description</span>
        <textarea rows={2} value={scenario.description ?? ''} onChange={(e) => onChange({ ...scenario, description: e.target.value || undefined })} />
      </label>
      <label className="field">
        <span>start step</span>
        <select value={scenario.start} onChange={(e) => onChange({ ...scenario, start: e.target.value })}>
          {scenario.steps.map((s) => (
            <option key={s.id}>{s.id}</option>
          ))}
        </select>
      </label>
      <label className="field">
        <span>on any error, go to</span>
        <select
          value={scenario.onError?.goto ?? ''}
          onChange={(e) => onChange({ ...scenario, onError: e.target.value ? { ...scenario.onError, goto: e.target.value } : undefined })}
        >
          <option value="">— (stop the run)</option>
          {scenario.steps.map((s) => (
            <option key={s.id}>{s.id}</option>
          ))}
        </select>
      </label>
      <div className="field">
        <span>inputs and variables</span>
        <p className="small">
          {nInputs} input{nInputs === 1 ? '' : 's'}, {nVars} variable{nVars === 1 ? '' : 's'}.{' '}
          <button className="link" onClick={onOpenVariables}>
            Open the Variables tab
          </button>
        </p>
      </div>
      <label className="field">
        <span>outputs (one file per line)</span>
        <textarea
          rows={2}
          className="mono"
          placeholder="{{inputs.csvPath}}"
          value={outputsText}
          onChange={(e) => setOutputsText(e.target.value)}
          onBlur={() => {
            const list = outputsText.split('\n').map((l) => l.trim()).filter(Boolean);
            onChange({ ...scenario, outputs: list.length ? list : undefined });
          }}
        />
      </label>
      <p className="hint">Select a step to edit it. Drag from a coloured dot at the bottom of a step to another step to connect them.</p>
    </div>
  );
}
