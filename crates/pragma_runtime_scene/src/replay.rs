//! Recording `FrameInput` and replaying it (DECISIONS #28, #52).
//!
//! A frame is a function of the world and its `FrameInput`, so the inputs of a session replayed
//! through a manual clock reproduce its world hashes. A [`Recorder`] keeps the last frames in
//! a bounded ring and optionally appends every frame to a file; a [`Replayer`] refills a
//! `FrameInput` from a [`Recording`].
//!
//! What a record holds: the frame's time (`now`), its control events, and *extras*, named
//! reflected values the runner supplies for the inputs only it can see — its typed external
//! events and the payloads of async results are type-erased in `FrameInput`, so the runner
//! encodes the ones it wants recorded (for scene loads, the source text) and puts them back
//! into the input itself when it replays.

use std::collections::VecDeque;
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::time::Duration;

use pragma_runtime_core::{ControlEvent, FrameInput};
use pragma_runtime_reflect::Value;

use crate::ParseError;

/// What went wrong recording or reading a replay.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum ReplayError {
    /// The recording is not valid text.
    #[error(transparent)]
    Parse(#[from] ParseError),
    /// A control event this version cannot record.
    #[error("the control event {0} cannot be recorded")]
    UnrecordableControl(String),
    /// The frame time does not fit 64 bits of nanoseconds.
    #[error("the frame time is too large to record")]
    TimeOverflow,
    /// A file could not be written.
    #[error("{path}: {message}")]
    Io {
        /// The path.
        path: String,
        /// The operating system's message.
        message: String,
    },
}

/// One recorded frame.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct FrameRecord {
    /// The frame's time since the start, as given to the app.
    pub now: Duration,
    /// The control events of the frame.
    pub control: Vec<ControlEvent>,
    /// Inputs the runner recorded by name.
    pub extras: Vec<(String, Value)>,
}

fn control_to_value(event: &ControlEvent) -> Result<Value, ReplayError> {
    Ok(match *event {
        ControlEvent::Exit => Value::unit_variant("Exit"),
        ControlEvent::SetTimeScale(s) => one("SetTimeScale", Value::F64(s)),
        ControlEvent::SetPaused(p) => one("SetPaused", Value::Bool(p)),
        ControlEvent::Step(n) => one("Step", Value::U64(u64::from(n))),
        ControlEvent::Suspend => Value::unit_variant("Suspend"),
        ControlEvent::Resume => Value::unit_variant("Resume"),
        ref other => return Err(ReplayError::UnrecordableControl(format!("{other:?}"))),
    })
}

fn one(variant: &str, value: Value) -> Value {
    Value::Enum {
        variant: variant.to_owned(),
        fields: vec![("0".to_owned(), value)],
    }
}

fn control_from_value(value: &Value) -> Option<ControlEvent> {
    let Value::Enum { variant, fields } = value else {
        return None;
    };
    let arg = fields.first().map(|(_, v)| v);
    match (variant.as_str(), arg) {
        ("Exit", None) => Some(ControlEvent::Exit),
        ("Suspend", None) => Some(ControlEvent::Suspend),
        ("Resume", None) => Some(ControlEvent::Resume),
        ("SetTimeScale", Some(v)) => v.as_f64().map(ControlEvent::SetTimeScale),
        ("SetPaused", Some(Value::Bool(p))) => Some(ControlEvent::SetPaused(*p)),
        ("Step", Some(Value::U64(n))) => u32::try_from(*n).ok().map(ControlEvent::Step),
        _ => None,
    }
}

impl FrameRecord {
    /// The record of `input` with `extras`.
    ///
    /// # Errors
    ///
    /// [`ReplayError::UnrecordableControl`], [`ReplayError::TimeOverflow`].
    pub fn from_input(
        input: &FrameInput,
        extras: Vec<(String, Value)>,
    ) -> Result<Self, ReplayError> {
        for event in &input.control {
            control_to_value(event)?;
        }
        if u64::try_from(input.now.as_nanos()).is_err() {
            return Err(ReplayError::TimeOverflow);
        }
        Ok(Self {
            now: input.now,
            control: input.control.clone(),
            extras,
        })
    }

    fn to_value(&self) -> Value {
        Value::Struct(vec![
            (
                "now".to_owned(),
                Value::U64(u64::try_from(self.now.as_nanos()).unwrap_or(u64::MAX)),
            ),
            (
                "control".to_owned(),
                Value::List(
                    self.control
                        .iter()
                        .filter_map(|c| control_to_value(c).ok())
                        .collect(),
                ),
            ),
            (
                "extras".to_owned(),
                Value::List(
                    self.extras
                        .iter()
                        .map(|(n, v)| {
                            Value::Struct(vec![
                                ("name".to_owned(), Value::String(n.clone())),
                                ("value".to_owned(), v.clone()),
                            ])
                        })
                        .collect(),
                ),
            ),
        ])
    }

    pub(crate) fn from_value(value: &Value) -> Option<Self> {
        let Value::U64(nanos) = value.field("now")? else {
            return None;
        };
        let Value::List(control) = value.field("control")? else {
            return None;
        };
        let Value::List(extras) = value.field("extras")? else {
            return None;
        };
        Some(Self {
            now: Duration::from_nanos(*nanos),
            control: control
                .iter()
                .map(control_from_value)
                .collect::<Option<_>>()?,
            extras: extras
                .iter()
                .map(|e| match (e.field("name")?, e.field("value")?) {
                    (Value::String(n), v) => Some((n.clone(), v.clone())),
                    _ => None,
                })
                .collect::<Option<_>>()?,
        })
    }

    /// Fills `input` with the record: clears it, sets the time and the control events. The
    /// extras are the caller's to put back.
    pub fn fill(&self, input: &mut FrameInput) {
        input.clear();
        input.now = self.now;
        input.control.extend(self.control.iter().copied());
    }
}

/// The frames of a session.
///
/// ```
/// use std::time::Duration;
/// use pragma_runtime_scene::{Recorder, Recording};
/// use pragma_runtime_scene::app::core::FrameInput;
///
/// let mut recorder = Recorder::new(100);
/// recorder.record(&FrameInput::at(Duration::from_millis(16)), Vec::new())?;
/// let text = recorder.recording().to_text();
/// assert_eq!(Recording::from_text(&text)?, recorder.recording());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
pub struct Recording {
    /// The frame number of the first record (the ring may have dropped earlier frames).
    pub first_frame: u64,
    /// The frames.
    pub frames: Vec<FrameRecord>,
}

const HEADER: &str = "pragma-replay 1";

impl Recording {
    /// The recording as text: a header and one `frame <n> <record>` line per frame.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut out = format!("{HEADER}\n");
        for (i, frame) in self.frames.iter().enumerate() {
            out.push_str(&frame_line(
                self.first_frame.saturating_add(i as u64),
                frame,
            ));
        }
        out
    }

    /// Parses a recording.
    ///
    /// # Errors
    ///
    /// [`ReplayError::Parse`].
    pub fn from_text(text: &str) -> Result<Self, ReplayError> {
        crate::text::parse_replay(text).map_err(ReplayError::from)
    }

    /// A replayer over the frames.
    #[must_use]
    pub fn replayer(&self) -> Replayer<'_> {
        Replayer {
            frames: &self.frames,
            next: 0,
        }
    }
}

fn frame_line(index: u64, frame: &FrameRecord) -> String {
    let mut line = format!("frame {index} ");
    crate::text::write_value_inline(&mut line, &frame.to_value());
    line.push('\n');
    line
}

/// Records frames into a bounded ring and, optionally, a file.
#[derive(Debug)]
pub struct Recorder {
    capacity: usize,
    ring: VecDeque<FrameRecord>,
    recorded: u64,
    file: Option<(File, String)>,
}

impl Recorder {
    /// A recorder that keeps the last `capacity` frames in memory.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            ring: VecDeque::new(),
            recorded: 0,
            file: None,
        }
    }

    /// As [`new`](Self::new), and every frame is also appended to the file `path` (created
    /// now, with the header), so a crash leaves the whole session on disk up to the last frame.
    ///
    /// # Errors
    ///
    /// [`ReplayError::Io`].
    pub fn with_file(capacity: usize, path: &Path) -> Result<Self, ReplayError> {
        let name = path.display().to_string();
        let io = |e: std::io::Error| ReplayError::Io {
            path: name.clone(),
            message: e.to_string(),
        };
        let mut file = File::create(path).map_err(io)?;
        writeln!(file, "{HEADER}").map_err(io)?;
        let mut recorder = Self::new(capacity);
        recorder.file = Some((file, name));
        Ok(recorder)
    }

    /// Records the frame in `input` (call it after the runner filled the input, before
    /// `App::frame`).
    ///
    /// # Errors
    ///
    /// [`ReplayError::UnrecordableControl`], [`ReplayError::TimeOverflow`], [`ReplayError::Io`].
    pub fn record(
        &mut self,
        input: &FrameInput,
        extras: Vec<(String, Value)>,
    ) -> Result<(), ReplayError> {
        let record = FrameRecord::from_input(input, extras)?;
        if let Some((file, name)) = &mut self.file {
            file.write_all(frame_line(self.recorded, &record).as_bytes())
                .and_then(|()| file.flush())
                .map_err(|e| ReplayError::Io {
                    path: name.clone(),
                    message: e.to_string(),
                })?;
        }
        if self.ring.len() >= self.capacity {
            self.ring.pop_front();
        }
        self.ring.push_back(record);
        self.recorded = self.recorded.saturating_add(1);
        Ok(())
    }

    /// The frames recorded so far, in all.
    #[must_use]
    pub const fn recorded(&self) -> u64 {
        self.recorded
    }

    /// The frames in the ring: the last `capacity`.
    #[must_use]
    pub fn recording(&self) -> Recording {
        Recording {
            first_frame: self.recorded.saturating_sub(self.ring.len() as u64),
            frames: self.ring.iter().cloned().collect(),
        }
    }
}

/// Refills a `FrameInput` from a [`Recording`], frame by frame.
#[derive(Debug)]
pub struct Replayer<'a> {
    frames: &'a [FrameRecord],
    next: usize,
}

impl<'a> Replayer<'a> {
    /// Fills `input` with the next frame and returns its record (for the extras), or `None` at
    /// the end.
    pub fn next_into(&mut self, input: &mut FrameInput) -> Option<&'a FrameRecord> {
        let record = self.frames.get(self.next)?;
        self.next = self.next.saturating_add(1);
        record.fill(input);
        Some(record)
    }

    /// The frames left.
    #[must_use]
    pub fn remaining(&self) -> usize {
        self.frames.len().saturating_sub(self.next)
    }
}
