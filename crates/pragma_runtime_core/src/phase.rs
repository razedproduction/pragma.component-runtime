//! The phases of a frame (DECISIONS #11).

use std::fmt;

/// One of the fixed phases of a frame (`docs/architecture.md` §5, DECISIONS #11).
///
/// A frame runs `First`, `PreUpdate`, `FixedUpdate` 0..k times, `Update`, `PostUpdate`,
/// `Extract`, the render stage (not a phase: render tasks never see the world) and `Last`. Each
/// phase is one `pragma_ecs` schedule; its exclusive steps run after its sync point. Modules add
/// systems to phases and cannot add phases.
///
/// ```
/// use pragma_runtime_core::Phase;
///
/// assert_eq!(Phase::ALL.len(), Phase::COUNT);
/// assert_eq!(Phase::ALL[2], Phase::FixedUpdate);
/// assert_eq!(Phase::Update.to_string(), "Update");
/// assert!(Phase::First < Phase::Last); // ordered as they run
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Phase {
    /// Applies `FrameInput`: time, async results, control events.
    First,
    /// Input mapping, commands from the network and tools.
    PreUpdate,
    /// The fixed step, run 0..k times per frame (DECISIONS #12).
    FixedUpdate,
    /// Variable-rate gameplay.
    Update,
    /// Writebacks and propagation.
    PostUpdate,
    /// Builds the buffers the render stage consumes.
    Extract,
    /// The end of the frame; events are updated after it (DECISIONS #34).
    Last,
}

impl Phase {
    /// The number of phases.
    ///
    /// ```
    /// assert_eq!(pragma_runtime_core::Phase::COUNT, 7);
    /// ```
    pub const COUNT: usize = 7;

    /// Every phase, in the order a frame runs them.
    ///
    /// ```
    /// use pragma_runtime_core::Phase;
    ///
    /// assert!(Phase::ALL.windows(2).all(|w| w[0] < w[1]));
    /// ```
    pub const ALL: [Self; Self::COUNT] = [
        Self::First,
        Self::PreUpdate,
        Self::FixedUpdate,
        Self::Update,
        Self::PostUpdate,
        Self::Extract,
        Self::Last,
    ];

    /// The phase's position in [`Phase::ALL`].
    ///
    /// ```
    /// use pragma_runtime_core::Phase;
    ///
    /// assert_eq!(Phase::Last.index(), 6);
    /// ```
    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }

    /// The phase's name.
    ///
    /// ```
    /// assert_eq!(pragma_runtime_core::Phase::PostUpdate.name(), "PostUpdate");
    /// ```
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::First => "First",
            Self::PreUpdate => "PreUpdate",
            Self::FixedUpdate => "FixedUpdate",
            Self::Update => "Update",
            Self::PostUpdate => "PostUpdate",
            Self::Extract => "Extract",
            Self::Last => "Last",
        }
    }
}

impl fmt::Display for Phase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// One value per [`Phase`], without indexing: the schedules, exclusive steps or times of every
/// phase.
///
/// ```
/// use pragma_runtime_core::{Phase, PerPhase};
///
/// let mut runs = PerPhase::from_fn(|_| 0_u32);
/// *runs.get_mut(Phase::FixedUpdate) += 3;
/// assert_eq!(*runs.get(Phase::FixedUpdate), 3);
/// assert_eq!(runs.iter().map(|(_, n)| *n).sum::<u32>(), 3);
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct PerPhase<T> {
    /// [`Phase::First`].
    pub first: T,
    /// [`Phase::PreUpdate`].
    pub pre_update: T,
    /// [`Phase::FixedUpdate`].
    pub fixed_update: T,
    /// [`Phase::Update`].
    pub update: T,
    /// [`Phase::PostUpdate`].
    pub post_update: T,
    /// [`Phase::Extract`].
    pub extract: T,
    /// [`Phase::Last`].
    pub last: T,
}

impl<T> PerPhase<T> {
    /// Builds the value of every phase with `f`, in phase order.
    ///
    /// ```
    /// use pragma_runtime_core::{Phase, PerPhase};
    ///
    /// let names = PerPhase::from_fn(Phase::name);
    /// assert_eq!(names.extract, "Extract");
    /// ```
    pub fn from_fn(mut f: impl FnMut(Phase) -> T) -> Self {
        Self {
            first: f(Phase::First),
            pre_update: f(Phase::PreUpdate),
            fixed_update: f(Phase::FixedUpdate),
            update: f(Phase::Update),
            post_update: f(Phase::PostUpdate),
            extract: f(Phase::Extract),
            last: f(Phase::Last),
        }
    }

    /// The value of `phase`.
    ///
    /// ```
    /// use pragma_runtime_core::{Phase, PerPhase};
    ///
    /// assert_eq!(*PerPhase::from_fn(Phase::index).get(Phase::Update), 3);
    /// ```
    #[must_use]
    pub const fn get(&self, phase: Phase) -> &T {
        match phase {
            Phase::First => &self.first,
            Phase::PreUpdate => &self.pre_update,
            Phase::FixedUpdate => &self.fixed_update,
            Phase::Update => &self.update,
            Phase::PostUpdate => &self.post_update,
            Phase::Extract => &self.extract,
            Phase::Last => &self.last,
        }
    }

    /// The value of `phase`, mutably.
    ///
    /// ```
    /// use pragma_runtime_core::{Phase, PerPhase};
    ///
    /// let mut flags = PerPhase::<bool>::default();
    /// *flags.get_mut(Phase::Last) = true;
    /// assert!(flags.last);
    /// ```
    pub const fn get_mut(&mut self, phase: Phase) -> &mut T {
        match phase {
            Phase::First => &mut self.first,
            Phase::PreUpdate => &mut self.pre_update,
            Phase::FixedUpdate => &mut self.fixed_update,
            Phase::Update => &mut self.update,
            Phase::PostUpdate => &mut self.post_update,
            Phase::Extract => &mut self.extract,
            Phase::Last => &mut self.last,
        }
    }

    /// Every phase with its value, in phase order.
    ///
    /// ```
    /// use pragma_runtime_core::{Phase, PerPhase};
    ///
    /// let order: Vec<Phase> = PerPhase::<()>::default().iter().map(|(p, _)| p).collect();
    /// assert_eq!(order, Phase::ALL);
    /// ```
    pub fn iter(&self) -> impl Iterator<Item = (Phase, &T)> {
        Phase::ALL
            .into_iter()
            .map(move |phase| (phase, self.get(phase)))
    }

    /// Converts every value with `f`, in phase order, stopping at the first error.
    ///
    /// ```
    /// use pragma_runtime_core::{Phase, PerPhase};
    ///
    /// let parsed: Result<PerPhase<u8>, std::num::ParseIntError> =
    ///     PerPhase::from_fn(|_| "7").try_map(|_, s| s.parse());
    /// assert_eq!(parsed.unwrap().first, 7);
    /// ```
    ///
    /// # Errors
    ///
    /// The first error `f` returns.
    pub fn try_map<U, E>(
        self,
        mut f: impl FnMut(Phase, T) -> Result<U, E>,
    ) -> Result<PerPhase<U>, E> {
        Ok(PerPhase {
            first: f(Phase::First, self.first)?,
            pre_update: f(Phase::PreUpdate, self.pre_update)?,
            fixed_update: f(Phase::FixedUpdate, self.fixed_update)?,
            update: f(Phase::Update, self.update)?,
            post_update: f(Phase::PostUpdate, self.post_update)?,
            extract: f(Phase::Extract, self.extract)?,
            last: f(Phase::Last, self.last)?,
        })
    }
}
