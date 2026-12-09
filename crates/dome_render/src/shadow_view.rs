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

pub(crate) struct ShadowView<K> {
    key: Option<K>,
    planes: [Vec4; 6],
    dirty: bool,
}

impl<K: PartialEq> ShadowView<K> {
    fn new() -> Self {
        Self {
            key: None,
            planes: [Vec4::ZERO; 6],
            dirty: true,
        }
    }

    fn plan(&mut self, key: K, clip: Mat4, swept: &[(Vec3, f32)]) -> bool {
        if self.key.as_ref() != Some(&key) {
            self.key = Some(key);
            self.planes = View::of(clip).planes;
            self.dirty = true;
        }
        if !self.dirty && swept.iter().any(|held| circles(&self.planes, *held)) {
            self.dirty = true;
        }
        self.dirty
    }
}

pub(crate) struct ShadowViews<K> {
    views: Vec<ShadowView<K>>,
    redrawn: u32,
}

impl<K: PartialEq> ShadowViews<K> {
    pub(crate) fn new() -> Self {
        Self {
            views: Vec::new(),
            redrawn: 0,
        }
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
            view.dirty = true;
        }
    }

    pub(crate) fn invalidate_at(&mut self, index: usize) {
        self.views[index].dirty = true;
    }

    pub(crate) fn begin(&mut self) {
        self.redrawn = 0;
    }

    pub(crate) fn plan(&mut self, index: usize, key: K, clip: Mat4, swept: &[(Vec3, f32)]) -> bool {
        self.views[index].plan(key, clip, swept)
    }

    pub(crate) fn key(&self, index: usize) -> Option<K>
    where
        K: Copy,
    {
        self.views.get(index).and_then(|view| view.key)
    }

    pub(crate) fn dirty(&self, index: usize) -> bool {
        self.views[index].dirty
    }

    pub(crate) fn redraw(&mut self, index: usize) {
        self.views[index].dirty = false;
        self.redrawn += 1;
    }

    pub(crate) fn redrawn(&self) -> u32 {
        self.redrawn
    }
}

fn circles(planes: &[Vec4; 6], (center, radius): (Vec3, f32)) -> bool {
    !planes.iter().any(|plane| {
        plane.x * center.x + plane.y * center.y + plane.z * center.z + plane.w < -radius
    })
}
