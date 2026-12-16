use serde::{Deserialize, Serialize};
use std::time::Instant;
use tracing::debug;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MacroStep {
    Click {
        x: u16,
        y: u16,
    },
    DoubleClick {
        x: u16,
        y: u16,
    },
    RightClick {
        x: u16,
        y: u16,
    },
    Drag {
        from_x: u16,
        from_y: u16,
        to_x: u16,
        to_y: u16,
    },
    TypeText {
        text: String,
    },
    KeyPress {
        keysym: u32,
    },
    KeyCombo {
        modifiers: Vec<u32>,
        key: u32,
    },
    Screenshot {
        path: String,
    },
    WaitMs {
        ms: u64,
    },
    /// Wait until a pixel matches; on timeout run `on_timeout` steps (or fail if empty).
    WaitForPixel {
        x: u16,
        y: u16,
        r: u8,
        g: u8,
        b: u8,
        tolerance: u8,
        timeout_ms: u64,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        on_timeout: Vec<MacroStep>,
    },
    /// Assert that the average colour of a screen region matches an expected value.
    /// On timeout, run `on_timeout` steps instead of failing (if non-empty).
    VerifyRegion {
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        expected_r: u8,
        expected_g: u8,
        expected_b: u8,
        tolerance: u8,
        timeout_ms: u64,
        label: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        on_timeout: Vec<MacroStep>,
    },
    /// Assert that OCR text in a region matches; on timeout run `on_timeout` steps.
    VerifyRegionOcr {
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        expected_text: String,
        timeout_ms: u64,
        label: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        on_timeout: Vec<MacroStep>,
    },
    Comment {
        text: String,
    },
    /// Named section that groups child steps.  `steps` may be empty (backward-compatible
    /// flat header) or contain child steps that execute as a unit.
    Group {
        name: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        steps: Vec<MacroStep>,
    },
    /// Check a pixel colour once; execute `on_pass` steps if it matches, else `on_fail`.
    IfPixelMatch {
        x: u16,
        y: u16,
        r: u8,
        g: u8,
        b: u8,
        tolerance: u8,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        on_pass: Vec<MacroStep>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        on_fail: Vec<MacroStep>,
    },
    /// Check a region's average colour once; execute `on_pass` or `on_fail` steps.
    IfRegionMatch {
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        expected_r: u8,
        expected_g: u8,
        expected_b: u8,
        tolerance: u8,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        on_pass: Vec<MacroStep>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        on_fail: Vec<MacroStep>,
    },
    /// Compare a screen region pixel-by-pixel against a stored reference image.
    /// `reference_png` holds a base64-encoded PNG captured at design time.
    /// A pixel matches when all RGB channels are within `tolerance`.
    /// The step passes when at least `match_pct` fraction of pixels match.
    /// On timeout runs `on_timeout` steps (or fails if empty).
    VerifyRegionImage {
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        /// Base64-encoded PNG of the reference region (captured at design time).
        #[serde(default, skip_serializing_if = "String::is_empty")]
        reference_png: String,
        /// Per-channel pixel tolerance (0 = exact, 255 = any).
        tolerance: u8,
        /// Fraction of pixels that must be within tolerance (0.0–1.0).
        match_pct: f32,
        timeout_ms: u64,
        label: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        on_timeout: Vec<MacroStep>,
    },
    /// Run OCR on a region once; execute `on_pass` if text is found, else `on_fail`.
    IfOcrContains {
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        expected_text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        on_pass: Vec<MacroStep>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        on_fail: Vec<MacroStep>,
    },
    /// Invoke a named subroutine defined in `Macro::subs`.
    CallSub {
        name: String,
    },
    /// Named anchor; no-op at execution but a target for `JumpTo`.
    Label {
        name: String,
    },
    /// Jump to a `Label` step in the top-level step list.
    JumpTo {
        label: String,
    },
    /// Run the inner `steps` exactly `count` times.
    /// If a branch inside the loop redirects to an outer label the jump
    /// propagates out of the loop normally.
    Repeat {
        count: u32,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        steps: Vec<MacroStep>,
    },
}

/// A named, reusable sequence of steps.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sub {
    pub name: String,
    #[serde(default)]
    pub steps: Vec<MacroStep>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Macro {
    pub name: String,
    pub steps: Vec<MacroStep>,
    /// VNC screen resolution at recording time.  0 = unknown.
    /// Used to scale coordinates when replaying on a different resolution.
    #[serde(default)]
    pub record_w: u16,
    #[serde(default)]
    pub record_h: u16,
    /// Named reusable step sequences callable via `CallSub`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subs: Vec<Sub>,
}

impl Macro {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            steps: Vec::new(),
            record_w: 0,
            record_h: 0,
            subs: Vec::new(),
        }
    }

    /// The macro with its positions and areas moved to a `width`×`height`
    /// screen, when it says which size it was recorded at and that is
    /// another one. Reference pictures stay as they are: they are
    /// resized when compared.
    pub fn fitted(&self, width: u16, height: u16) -> Self {
        if self.record_w == 0
            || self.record_h == 0
            || (self.record_w, self.record_h) == (width, height)
        {
            return self.clone();
        }
        let across = width as f64 / self.record_w as f64;
        let down = height as f64 / self.record_h as f64;
        fn fit(value: &mut serde_json::Value, across: f64, down: f64) {
            match value {
                serde_json::Value::Array(items) => {
                    items.iter_mut().for_each(|item| fit(item, across, down))
                }
                serde_json::Value::Object(fields) => {
                    for (key, field) in fields.iter_mut() {
                        let (by, least) = match key.as_str() {
                            "x" | "from_x" | "to_x" => (across, 0.0),
                            "y" | "from_y" | "to_y" => (down, 0.0),
                            "w" => (across, 1.0),
                            "h" => (down, 1.0),
                            _ => {
                                fit(field, across, down);
                                continue;
                            }
                        };
                        if let Some(was) = field.as_u64() {
                            let now = (was as f64 * by).round().clamp(least, u16::MAX as f64);
                            *field = serde_json::json!(now as u16);
                        }
                    }
                }
                _ => {}
            }
        }
        let moved = |steps: &Vec<MacroStep>| -> Vec<MacroStep> {
            let mut value = serde_json::to_value(steps).unwrap_or_default();
            fit(&mut value, across, down);
            // The same steps with other numbers; they read back as steps.
            serde_json::from_value(value).unwrap_or_else(|_| steps.clone())
        };
        Self {
            name: self.name.clone(),
            steps: moved(&self.steps),
            record_w: width,
            record_h: height,
            subs: self
                .subs
                .iter()
                .map(|sub| Sub { name: sub.name.clone(), steps: moved(&sub.steps) })
                .collect(),
        }
    }

    pub fn add(&mut self, step: MacroStep) {
        self.steps.push(step);
    }

    pub fn save(&self, path: &str) -> anyhow::Result<()> {
        let json = serde_json::to_string_pretty(self)?;
        std::fs::write(path, json)?;
        Ok(())
    }

    pub fn load(path: &str) -> anyhow::Result<Self> {
        let json = std::fs::read_to_string(path)?;
        Ok(serde_json::from_str(&json)?)
    }
}

/// Records user actions as a sequence of `MacroStep`s, inserting timing delays.
pub struct MacroRecorder {
    steps: Vec<MacroStep>,
    last_event: Option<Instant>,
}

impl MacroRecorder {
    pub fn new() -> Self {
        Self {
            steps: Vec::new(),
            last_event: None,
        }
    }

    pub fn record(&mut self, step: MacroStep) {
        if let Some(last) = self.last_event {
            let ms = last.elapsed().as_millis() as u64;
            if ms > 50 {
                self.steps.push(MacroStep::WaitMs { ms });
            }
        }
        self.last_event = Some(Instant::now());
        debug!("Recorded: {step:?}");
        self.steps.push(step);
    }

    pub fn finish(self, name: impl Into<String>) -> Macro {
        Macro {
            name: name.into(),
            steps: self.steps,
            record_w: 0,
            record_h: 0,
            subs: Vec::new(),
        }
    }
}

impl Default for MacroRecorder {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod fitting_tests {
    use super::*;

    #[test]
    fn a_macro_is_fitted_to_another_screen_size() {
        let text = r#"{"name": "m", "record_w": 1024, "record_h": 600, "steps": [
            {"type": "click", "x": 512, "y": 300},
            {"type": "key_combo", "modifiers": [65507], "key": 99},
            {"type": "verify_region", "x": 100, "y": 50, "w": 1, "h": 1, "expected_r": 1,
             "expected_g": 2, "expected_b": 3, "tolerance": 4, "timeout_ms": 5, "label": "l",
             "on_timeout": [{"type": "drag", "from_x": 0, "from_y": 0, "to_x": 1023, "to_y": 599}]},
            {"type": "repeat", "count": 2, "steps": [{"type": "call_sub", "name": "s"}]}],
            "subs": [{"name": "s", "steps": [{"type": "right_click", "x": 1000, "y": 590}]}]}"#;
        let recorded: Macro = serde_json::from_str(text).unwrap();
        let fitted = serde_json::to_value(recorded.fitted(800, 480)).unwrap();
        assert_eq!(fitted["steps"][0], serde_json::json!({"type": "click", "x": 400, "y": 240}));
        assert_eq!(fitted["steps"][1]["key"], 99, "keys are not positions");
        let check = &fitted["steps"][2];
        assert_eq!((&check["x"], &check["y"]), (&serde_json::json!(78), &serde_json::json!(40)));
        assert_eq!((&check["w"], &check["h"]), (&serde_json::json!(1), &serde_json::json!(1)));
        assert_eq!(check["tolerance"], 4);
        assert_eq!(check["on_timeout"][0]["to_x"], 799);
        assert_eq!(check["on_timeout"][0]["to_y"], 479);
        assert_eq!(fitted["subs"][0]["steps"][0]["x"], 781);
        assert_eq!((&fitted["record_w"], &fitted["record_h"]), (&serde_json::json!(800), &serde_json::json!(480)));

        // The size it was recorded at, or none known: nothing moves.
        let same = serde_json::to_value(recorded.fitted(1024, 600)).unwrap();
        assert_eq!(same, serde_json::to_value(&recorded).unwrap());
        let mut unknown = recorded.clone();
        unknown.record_w = 0;
        assert_eq!(serde_json::to_value(unknown.fitted(800, 480)).unwrap()["steps"][0]["x"], 512);
    }
}
