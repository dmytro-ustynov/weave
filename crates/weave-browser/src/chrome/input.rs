//! Finding elements and acting on them: targets (CSS, XPath, text, role,
//! label, frames, shadow DOM), mouse and keyboard, with or without the
//! human-like rhythm from [`crate::human`].

use std::time::Duration;

use chromey::cdp::browser_protocol::dom::{
    BackendNodeId, DescribeNodeParams, FocusParams, GetContentQuadsParams, ResolveNodeParams,
    ScrollIntoViewIfNeededParams,
};
use chromey::cdp::browser_protocol::input::{
    DispatchDragEventParams, DispatchDragEventType, DispatchKeyEventParams, DispatchKeyEventType,
    DispatchMouseEventParams, DispatchMouseEventType, DragData, EventDragIntercepted,
    InsertTextParams, MouseButton, SetInterceptDragsParams,
};
use chromey::cdp::js_protocol::runtime::{
    CallArgument, CallFunctionOnParams, EvaluateParams, RemoteObjectId,
};
use futures::StreamExt;
use serde_json::{Value, json};

use super::{ChromeDriver, proto};
use crate::human::{self, Pt};
use crate::target::FIND_JS;
use crate::{DragTo, DriverError, Result, Target};

/// An element found in the page (or one of its frames).
#[derive(Debug, Clone)]
pub(crate) struct El {
    pub object: RemoteObjectId,
    pub backend: BackendNodeId,
}

/// A box on screen, viewport CSS pixels.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// The function declaration of `find.js`, without its leading comments.
pub(crate) fn find_fn() -> &'static str {
    let start = FIND_JS.find("\nfunction").map_or(0, |i| i + 1);
    &FIND_JS[start..]
}

impl ChromeDriver {
    /// The `document` object of the active tab's main frame.
    async fn main_document(&self) -> Result<RemoteObjectId> {
        let res = self
            .page
            .execute(EvaluateParams {
                expression: "document".into(),
                return_by_value: Some(false),
                silent: Some(true),
                ..Default::default()
            })
            .await
            .map_err(proto)?;
        res.result
            .result
            .object_id
            .clone()
            .ok_or_else(|| proto("page has no document"))
    }

    /// The document inside an `<iframe>` element.
    async fn frame_document(&self, frame: &El) -> Result<RemoteObjectId> {
        let node = self
            .page
            .execute(DescribeNodeParams {
                object_id: Some(frame.object.clone()),
                depth: Some(1),
                pierce: Some(true),
                ..Default::default()
            })
            .await
            .map_err(proto)?
            .result
            .node
            .clone();
        let Some(doc) = node.content_document else {
            if self.opts.site_isolation && node.local_name == "iframe" && node.frame_id.is_some() {
                return Err(DriverError::Unsupported(
                    "Cannot access an isolated cross-origin iframe. If you trust the sites, set siteIsolation to false on the profile and restart the browser.".into(),
                ));
            }
            return Err(DriverError::Unsupported(format!(
                "the frame target is a <{}>, not an <iframe> with a loaded document",
                node.local_name
            )));
        };
        let res = self
            .page
            .execute(ResolveNodeParams {
                backend_node_id: Some(doc.backend_node_id),
                ..Default::default()
            })
            .await
            .map_err(proto)?;
        res.result
            .object
            .object_id
            .clone()
            .ok_or_else(|| proto("frame document has no object id"))
    }

    /// The document a target searches in: the page, or its (nested) frame.
    async fn scope_for(&self, target: &Target) -> Result<RemoteObjectId> {
        match &target.frame {
            None => self.main_document().await,
            Some(frame) => {
                let el = Box::pin(self.resolve(frame))
                    .await?
                    .ok_or_else(|| DriverError::NotFound((**frame).clone()))?;
                self.frame_document(&el).await
            }
        }
    }

    async fn call_find_spec(
        &self,
        doc: RemoteObjectId,
        target: &Target,
        highlight: bool,
    ) -> Result<Value> {
        let mut spec = target.spec();
        spec["highlight"] = json!(highlight);
        self.call_find_raw(doc, target, spec, "count").await
    }

    async fn call_find(&self, doc: RemoteObjectId, target: &Target, mode: &str) -> Result<Value> {
        self.call_find_raw(doc, target, target.spec(), mode).await
    }

    async fn call_find_raw(
        &self,
        doc: RemoteObjectId,
        target: &Target,
        spec: Value,
        mode: &str,
    ) -> Result<Value> {
        let params = CallFunctionOnParams {
            function_declaration: find_fn().into(),
            object_id: Some(doc),
            arguments: Some(vec![
                CallArgument {
                    value: Some(spec),
                    ..Default::default()
                },
                CallArgument {
                    value: Some(json!(mode)),
                    ..Default::default()
                },
            ]),
            return_by_value: Some(mode == "count"),
            silent: Some(true),
            ..Default::default()
        };
        let res = self.page.execute(params).await.map_err(proto)?;
        if let Some(ex) = &res.result.exception_details {
            let msg = ex
                .exception
                .as_ref()
                .and_then(|e| e.description.clone())
                .and_then(|d| d.lines().next().map(str::to_owned))
                .unwrap_or_else(|| ex.text.clone());
            return Err(DriverError::Unsupported(format!("target {target}: {msg}")));
        }
        let obj = &res.result.result;
        if mode == "count" {
            return Ok(obj.value.clone().unwrap_or(Value::Null));
        }
        Ok(match &obj.object_id {
            Some(id) => json!(id.inner()),
            None => Value::Null,
        })
    }

    /// Find the element now, without waiting. `None` if nothing matches.
    pub(crate) async fn resolve(&self, target: &Target) -> Result<Option<El>> {
        let doc = self.scope_for(target).await?;
        let found = self.call_find(doc, target, "find").await?;
        let Some(id) = found.as_str() else {
            return Ok(None);
        };
        let object = RemoteObjectId::new(id.to_owned());
        let node = self
            .page
            .execute(DescribeNodeParams {
                object_id: Some(object.clone()),
                ..Default::default()
            })
            .await
            .map_err(proto)?;
        Ok(Some(El {
            object,
            backend: node.result.node.backend_node_id,
        }))
    }

    pub(crate) async fn find(&self, target: &Target) -> Result<El> {
        self.resolve(target)
            .await?
            .ok_or_else(|| DriverError::NotFound(target.clone()))
    }

    pub(crate) async fn count_matches(&self, target: &Target, highlight: bool) -> Result<Vec<i64>> {
        let doc = match self.scope_for(target).await {
            Ok(doc) => doc,
            // No frame, no matches.
            Err(DriverError::NotFound(_)) => return Ok(vec![0; target.any.len()]),
            Err(e) => return Err(e),
        };
        let v = self.call_find_spec(doc, target, highlight).await?;
        Ok(v.as_array()
            .map(|a| a.iter().map(|n| n.as_i64().unwrap_or(-1)).collect())
            .unwrap_or_default())
    }

    /// Run `function () {...}` with `this` = the element, return its value.
    pub(crate) async fn call_on(&self, el: &El, func: &str, args: Vec<Value>) -> Result<Value> {
        let params = CallFunctionOnParams {
            function_declaration: func.into(),
            object_id: Some(el.object.clone()),
            arguments: Some(
                args.into_iter()
                    .map(|v| CallArgument {
                        value: Some(v),
                        ..Default::default()
                    })
                    .collect(),
            ),
            return_by_value: Some(true),
            await_promise: Some(true),
            silent: Some(true),
            ..Default::default()
        };
        let res = self.page.execute(params).await.map_err(proto)?;
        if let Some(ex) = &res.result.exception_details {
            return Err(proto(format!("script error: {}", ex.text)));
        }
        Ok(res.result.result.value.clone().unwrap_or(Value::Null))
    }

    pub(crate) async fn scroll_to(&self, el: &El) -> Result<()> {
        self.page
            .execute(ScrollIntoViewIfNeededParams {
                object_id: Some(el.object.clone()),
                ..Default::default()
            })
            .await
            .map_err(proto)?;
        Ok(())
    }

    /// The element's box in viewport coordinates (frames included).
    pub(crate) async fn rect(&self, el: &El) -> Result<Rect> {
        let res = self
            .page
            .execute(GetContentQuadsParams {
                object_id: Some(el.object.clone()),
                ..Default::default()
            })
            .await
            .map_err(proto)?;
        let q = res
            .result
            .quads
            .iter()
            .map(|q| q.inner())
            .find(|q| q.len() == 8)
            .ok_or_else(|| DriverError::Unsupported("element is not visible".into()))?;
        let xs = [q[0], q[2], q[4], q[6]];
        let ys = [q[1], q[3], q[5], q[7]];
        let (x0, x1) = (
            xs.iter().cloned().fold(f64::MAX, f64::min),
            xs.iter().cloned().fold(f64::MIN, f64::max),
        );
        let (y0, y1) = (
            ys.iter().cloned().fold(f64::MAX, f64::min),
            ys.iter().cloned().fold(f64::MIN, f64::max),
        );
        Ok(Rect {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        })
    }

    /// Scroll the element into view and pick the point to click.
    async fn aim(&mut self, el: &El) -> Result<(Pt, f64)> {
        self.scroll_to(el).await?;
        let r = self.rect(el).await?;
        let p = if self.human {
            human::click_point(&mut self.rng, r.x, r.y, r.w, r.h)
        } else {
            (r.x + r.w / 2.0, r.y + r.h / 2.0)
        };
        Ok((p, r.w.min(r.h)))
    }

    async fn mouse_event(
        &self,
        kind: DispatchMouseEventType,
        at: Pt,
        button: MouseButton,
        buttons: i64,
    ) -> Result<()> {
        let click_count = matches!(
            kind,
            DispatchMouseEventType::MousePressed | DispatchMouseEventType::MouseReleased
        )
        .then_some(1);
        self.page
            .execute(DispatchMouseEventParams {
                r#type: kind,
                x: at.0,
                y: at.1,
                button: Some(button),
                buttons: Some(buttons),
                click_count,
                ..Default::default()
            })
            .await
            .map_err(proto)?;
        Ok(())
    }

    /// Move the mouse to `to`: along a curve when human, else one jump.
    /// `buttons` = 1 while dragging.
    pub(crate) async fn move_mouse(&mut self, to: Pt, width: f64, buttons: i64) -> Result<()> {
        let button = if buttons == 1 {
            MouseButton::Left
        } else {
            MouseButton::None
        };
        if !self.human {
            self.mouse_event(DispatchMouseEventType::MouseMoved, to, button, buttons)
                .await?;
            self.mouse = to;
            return Ok(());
        }
        let path = human::mouse_path(&mut self.rng, &self.hand, self.mouse, to, width);
        for step in path {
            self.mouse_event(
                DispatchMouseEventType::MouseMoved,
                step.at,
                button.clone(),
                buttons,
            )
            .await?;
            self.mouse = step.at;
            if step.wait_ms > 0 {
                tokio::time::sleep(Duration::from_millis(step.wait_ms)).await;
            }
        }
        Ok(())
    }

    async fn pause(&mut self, lo: f64, hi: f64) {
        if self.human {
            let ms = self.rng.range(lo, hi) as u64;
            tokio::time::sleep(Duration::from_millis(ms)).await;
        }
    }

    pub(crate) async fn click_el(&mut self, el: &El) -> Result<()> {
        let (p, w) = self.aim(el).await?;
        self.move_mouse(p, w, 0).await?;
        self.pause(40.0, 120.0).await;
        self.mouse_event(
            DispatchMouseEventType::MousePressed,
            p,
            MouseButton::Left,
            1,
        )
        .await?;
        self.pause(45.0, 110.0).await;
        self.mouse_event(
            DispatchMouseEventType::MouseReleased,
            p,
            MouseButton::Left,
            0,
        )
        .await?;
        Ok(())
    }

    pub(crate) async fn hover_el(&mut self, el: &El) -> Result<()> {
        let (p, w) = self.aim(el).await?;
        self.move_mouse(p, w, 0).await
    }

    /// Click into the field (focus it directly if it can't be clicked) and
    /// type `text` key by key.
    pub(crate) async fn type_into(&mut self, el: &El, text: &str) -> Result<()> {
        if self.click_el(el).await.is_err() {
            self.page
                .execute(FocusParams {
                    object_id: Some(el.object.clone()),
                    ..Default::default()
                })
                .await
                .map_err(proto)?;
        }
        self.pause(120.0, 350.0).await;
        self.type_keys(text).await
    }

    pub(crate) async fn type_keys(&mut self, text: &str) -> Result<()> {
        let mut prev = None;
        for c in text.chars() {
            if self.human {
                let ms = human::key_delay(&mut self.rng, &self.hand, prev);
                tokio::time::sleep(Duration::from_millis(ms)).await;
                if c.is_ascii_alphabetic()
                    && self.rng.chance(self.hand.typo_rate)
                    && let Some(wrong) = human::neighbour_key(&mut self.rng, c)
                {
                    self.key_char(wrong).await?;
                    self.pause(150.0, 450.0).await;
                    self.key_named("Backspace", "Backspace", 8).await?;
                    self.pause(60.0, 160.0).await;
                }
            }
            self.key_char(c).await?;
            prev = Some(c);
        }
        Ok(())
    }

    async fn key_named(&self, key: &str, code: &str, vk: i64) -> Result<()> {
        for kind in [
            DispatchKeyEventType::RawKeyDown,
            DispatchKeyEventType::KeyUp,
        ] {
            self.page
                .execute(DispatchKeyEventParams {
                    r#type: kind,
                    key: Some(key.into()),
                    code: Some(code.into()),
                    windows_virtual_key_code: Some(vk),
                    native_virtual_key_code: Some(vk),
                    ..Default::default()
                })
                .await
                .map_err(proto)?;
        }
        Ok(())
    }

    /// One character as a key press: real key events for keys on a US
    /// keyboard, text input for everything else (é, я, emoji).
    async fn key_char(&self, c: char) -> Result<()> {
        if c == '\n' || c == '\r' {
            let down = DispatchKeyEventParams {
                r#type: DispatchKeyEventType::KeyDown,
                key: Some("Enter".into()),
                code: Some("Enter".into()),
                text: Some("\r".into()),
                unmodified_text: Some("\r".into()),
                windows_virtual_key_code: Some(13),
                native_virtual_key_code: Some(13),
                ..Default::default()
            };
            self.page.execute(down).await.map_err(proto)?;
            return self.key_up("Enter", "Enter", 13).await;
        }
        if c == '\t' {
            return self.key_named("Tab", "Tab", 9).await;
        }
        let Some((code, vk, shift)) = us_key(c) else {
            self.page
                .execute(InsertTextParams::new(c.to_string()))
                .await
                .map_err(proto)?;
            return Ok(());
        };
        let s = c.to_string();
        self.page
            .execute(DispatchKeyEventParams {
                r#type: DispatchKeyEventType::KeyDown,
                key: Some(s.clone()),
                code: Some(code.clone()),
                text: Some(s.clone()),
                unmodified_text: Some(s),
                windows_virtual_key_code: Some(vk),
                native_virtual_key_code: Some(vk),
                modifiers: shift.then_some(8),
                ..Default::default()
            })
            .await
            .map_err(proto)?;
        self.key_up(&c.to_string(), &code, vk).await
    }

    async fn key_up(&self, key: &str, code: &str, vk: i64) -> Result<()> {
        self.page
            .execute(DispatchKeyEventParams {
                r#type: DispatchKeyEventType::KeyUp,
                key: Some(key.into()),
                code: Some(code.into()),
                windows_virtual_key_code: Some(vk),
                native_virtual_key_code: Some(vk),
                ..Default::default()
            })
            .await
            .map_err(proto)?;
        Ok(())
    }

    pub(crate) async fn select_el(&mut self, el: &El, value: &str) -> Result<()> {
        let ok = self
            .call_on(
                el,
                r#"function (want) {
                    if (this.tagName !== 'SELECT') return 'not a <select>';
                    const norm = (s) => String(s).replace(/\s+/g, ' ').trim();
                    const opt = [...this.options].find((o) => o.value === want) ||
                        [...this.options].find((o) => norm(o.text) === norm(want));
                    if (!opt) return 'no option ' + JSON.stringify(want);
                    this.focus();
                    this.value = opt.value;
                    this.dispatchEvent(new Event('input', { bubbles: true }));
                    this.dispatchEvent(new Event('change', { bubbles: true }));
                    return true;
                }"#,
                vec![json!(value)],
            )
            .await?;
        match ok {
            Value::Bool(true) => Ok(()),
            Value::String(why) => Err(DriverError::Unsupported(why)),
            other => Err(proto(format!("selectOption: {other}"))),
        }
    }

    pub(crate) async fn drag_el(&mut self, from: &Target, to: DragTo) -> Result<()> {
        let src = self.find(from).await?;
        let (start, w) = self.aim(&src).await?;
        let end = match &to {
            DragTo::Offset(dx, dy) => (start.0 + dx, start.1 + dy),
            DragTo::Target(t) => {
                let dst = self.find(t).await?;
                let r = self.rect(&dst).await?;
                (r.x + r.w / 2.0, r.y + r.h / 2.0)
            }
        };
        let html5 = self
            .call_on(
                &src,
                "function () { return !!this.closest('[draggable=true]'); }",
                vec![],
            )
            .await?
            == Value::Bool(true);
        self.move_mouse(start, w, 0).await?;
        self.pause(60.0, 160.0).await;
        if html5 {
            return self.drag_html5(start, end).await;
        }
        self.mouse_event(
            DispatchMouseEventType::MousePressed,
            start,
            MouseButton::Left,
            1,
        )
        .await?;
        self.pause(80.0, 200.0).await;
        // Some libraries only start dragging after a few pixels of movement.
        let nudge = (start.0 + 3.0, start.1 + 2.0);
        self.move_mouse(nudge, 10.0, 1).await?;
        self.move_mouse_steps(nudge, end, 1).await?;
        self.pause(60.0, 160.0).await;
        self.mouse_event(
            DispatchMouseEventType::MouseReleased,
            end,
            MouseButton::Left,
            0,
        )
        .await?;
        Ok(())
    }

    /// Like `move_mouse`, but never a single jump: drag handlers need moves.
    async fn move_mouse_steps(&mut self, from: Pt, to: Pt, buttons: i64) -> Result<()> {
        if self.human {
            return self.move_mouse(to, 20.0, buttons).await;
        }
        for i in 1..=10 {
            let t = i as f64 / 10.0;
            let p = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
            self.mouse_event(
                DispatchMouseEventType::MouseMoved,
                p,
                MouseButton::Left,
                buttons,
            )
            .await?;
        }
        self.mouse = to;
        Ok(())
    }

    /// HTML5 drag and drop: Chrome hands the drag to us instead of the OS,
    /// and we deliver it to the drop point.
    async fn drag_html5(&mut self, start: Pt, end: Pt) -> Result<()> {
        let mut events = self
            .page
            .event_listener::<EventDragIntercepted>()
            .await
            .map_err(proto)?;
        self.page
            .execute(SetInterceptDragsParams::new(true))
            .await
            .map_err(proto)?;
        let result = async {
            self.mouse_event(
                DispatchMouseEventType::MousePressed,
                start,
                MouseButton::Left,
                1,
            )
            .await?;
            self.move_mouse_steps(start, ((start.0 + end.0) / 2.0, (start.1 + end.1) / 2.0), 1)
                .await?;
            let data: DragData = tokio::time::timeout(Duration::from_secs(3), events.next())
                .await
                .ok()
                .flatten()
                .map(|e| e.data.clone())
                .ok_or_else(|| proto("the page did not start a drag"))?;
            for kind in [
                DispatchDragEventType::DragEnter,
                DispatchDragEventType::DragOver,
                DispatchDragEventType::Drop,
            ] {
                self.page
                    .execute(DispatchDragEventParams::new(
                        kind,
                        end.0,
                        end.1,
                        data.clone(),
                    ))
                    .await
                    .map_err(proto)?;
            }
            self.mouse_event(
                DispatchMouseEventType::MouseReleased,
                end,
                MouseButton::Left,
                0,
            )
            .await?;
            self.mouse = end;
            Ok(())
        }
        .await;
        let _ = self.page.execute(SetInterceptDragsParams::new(false)).await;
        result
    }

    /// Scroll the page like a mouse wheel would, in notches.
    pub(crate) async fn wheel(&mut self, dx: i64, dy: i64) -> Result<()> {
        let at = self.mouse;
        let notches = ((dy.abs().max(dx.abs()) as f64) / 100.0).ceil().max(1.0) as i64;
        for i in 0..notches {
            let left_y = dy - dy / notches * i;
            let step_y = if i == notches - 1 {
                left_y
            } else {
                dy / notches
            };
            let left_x = dx - dx / notches * i;
            let step_x = if i == notches - 1 {
                left_x
            } else {
                dx / notches
            };
            self.page
                .execute(DispatchMouseEventParams {
                    r#type: DispatchMouseEventType::MouseWheel,
                    x: at.0,
                    y: at.1,
                    delta_x: Some(step_x as f64),
                    delta_y: Some(step_y as f64),
                    ..Default::default()
                })
                .await
                .map_err(proto)?;
            self.pause(30.0, 90.0).await;
        }
        Ok(())
    }
}

/// Key code, Windows virtual key code and whether Shift is held, for a
/// character on a US keyboard.
fn us_key(c: char) -> Option<(String, i64, bool)> {
    if c.is_ascii_alphabetic() {
        let up = c.to_ascii_uppercase();
        return Some((format!("Key{up}"), up as i64, c.is_ascii_uppercase()));
    }
    if c.is_ascii_digit() {
        return Some((format!("Digit{c}"), c as i64, false));
    }
    let (code, vk, shift) = match c {
        ' ' => ("Space", 32, false),
        '-' => ("Minus", 189, false),
        '_' => ("Minus", 189, true),
        '=' => ("Equal", 187, false),
        '+' => ("Equal", 187, true),
        ',' => ("Comma", 188, false),
        '<' => ("Comma", 188, true),
        '.' => ("Period", 190, false),
        '>' => ("Period", 190, true),
        '/' => ("Slash", 191, false),
        '?' => ("Slash", 191, true),
        ';' => ("Semicolon", 186, false),
        ':' => ("Semicolon", 186, true),
        '\'' => ("Quote", 222, false),
        '"' => ("Quote", 222, true),
        '[' => ("BracketLeft", 219, false),
        '{' => ("BracketLeft", 219, true),
        ']' => ("BracketRight", 221, false),
        '}' => ("BracketRight", 221, true),
        '\\' => ("Backslash", 220, false),
        '|' => ("Backslash", 220, true),
        '`' => ("Backquote", 192, false),
        '~' => ("Backquote", 192, true),
        '!' => ("Digit1", 49, true),
        '@' => ("Digit2", 50, true),
        '#' => ("Digit3", 51, true),
        '$' => ("Digit4", 52, true),
        '%' => ("Digit5", 53, true),
        '^' => ("Digit6", 54, true),
        '&' => ("Digit7", 55, true),
        '*' => ("Digit8", 56, true),
        '(' => ("Digit9", 57, true),
        ')' => ("Digit0", 48, true),
        _ => return None,
    };
    Some((code.to_owned(), vk, shift))
}
