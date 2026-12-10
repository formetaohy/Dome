use crate::abi::SHADOW_CASCADES;
use crate::view::View;
use dome_math::{Mat4, Vec3, Vec4};

const CASCADES: usize = SHADOW_CASCADES as usize;

pub(crate) struct ShadowPlan {
    cascades: [bool; CASCADES],
    cells: Vec<u32>,
}

impl Default for ShadowPlan {
    fn default() -> Self {
        Self {
            cascades: [false; CASCADES],
            cells: Vec::new(),
        }
    }
}

impl ShadowPlan {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn begin(&mut self) {
        self.cascades = [false; CASCADES];
        self.cells.clear();
    }

    pub(crate) fn mark_cascade(&mut self, cascade: usize) {
        self.cascades[cascade] = true;
    }

    pub(crate) fn mark_cell(&mut self, cell: usize) {
        self.cells.push(cell as u32);
    }

    pub(crate) fn cascade(&self, cascade: usize) -> bool {
        self.cascades[cascade]
    }

    pub(crate) fn any_cascade(&self) -> bool {
        self.cascades.iter().any(|held| *held)
    }

    pub(crate) fn cells(&self) -> &[u32] {
        &self.cells
    }

    pub(crate) fn any_cell(&self) -> bool {
        !self.cells.is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Due {
    Clean,
    Casters,
    Pose,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Occluder,
    Remainder,
}

impl Phase {
    pub(crate) fn of(record: u32) -> Self {
        if record < SHADOW_CASCADES {
            Self::Occluder
        } else {
            Self::Remainder
        }
    }

    pub(crate) fn record(self, cascade: u32) -> u32 {
        match self {
            Self::Occluder => cascade,
            Self::Remainder => SHADOW_CASCADES + cascade,
        }
    }
}

pub(crate) const PHASES: u32 = 2;

pub(crate) struct ShadowView<K> {
    key: Option<K>,
    planes: [Vec4; 6],
    due: Due,
}

impl<K: PartialEq> ShadowView<K> {
    fn new() -> Self {
        Self {
            key: None,
            planes: [Vec4::ZERO; 6],
            due: Due::Pose,
        }
    }

    fn plan(&mut self, key: K, clip: Mat4, swept: &[(Vec3, f32)]) -> Due {
        if self.key.as_ref() != Some(&key) {
            self.key = Some(key);
            self.planes = View::of(clip).planes;
            self.due = Due::Pose;
        }
        if self.due != Due::Pose && swept.iter().any(|held| circles(&self.planes, *held)) {
            self.due = Due::Casters;
        }
        self.due
    }
}

pub(crate) struct ShadowViews<K> {
    views: Vec<ShadowView<K>>,
}

impl<K: PartialEq> ShadowViews<K> {
    pub(crate) fn new() -> Self {
        Self { views: Vec::new() }
    }

    pub(crate) fn resize(&mut self, count: usize) {
        let held = self.views.len();
        self.views.resize_with(count, ShadowView::new);
        if count != held {
            self.invalidate();
        }
    }

    pub(crate) fn invalidate(&mut self) {
        for view in &mut self.views {
            view.due = Due::Casters;
        }
    }

    pub(crate) fn invalidate_at(&mut self, index: usize) {
        self.views[index].due = Due::Casters;
    }

    pub(crate) fn plan(&mut self, index: usize, key: K, clip: Mat4, swept: &[(Vec3, f32)]) -> Due {
        self.views[index].plan(key, clip, swept)
    }

    pub(crate) fn key(&self, index: usize) -> Option<K>
    where
        K: Copy,
    {
        self.views.get(index).and_then(|view| view.key)
    }

    pub(crate) fn redraw(&mut self, index: usize) {
        self.views[index].due = Due::Clean;
    }
}

fn circles(planes: &[Vec4; 6], (center, radius): (Vec3, f32)) -> bool {
    !planes.iter().any(|plane| {
        plane.x * center.x + plane.y * center.y + plane.z * center.z + plane.w < -radius
    })
}
