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
