use crate::abi::{SkinVertexRecord, Vertex};
use crate::mesh::MorphTarget;
use dome_ecs::StateHasher;
use dome_math::{Aabb, Vec3};
use std::collections::HashMap;
use std::mem::size_of;

pub(crate) const CLUSTER_TRIANGLES: usize = 64;
const LOD_MIN_TRIANGLES: usize = 512;
const LOD_CELLS: f32 = 24.0;
const BYTES_MAGIC: [u8; 8] = *b"DOMEMESH";
const BYTES_FORMAT: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Cluster {
    pub index_first: u32,
    pub index_count: u32,
    pub center: Vec3,
    pub radius: f32,
    pub axis: Vec3,
    pub sin: f32,
    pub joints: [u32; 8],
    pub joint_count: u32,
}

pub(crate) struct CookedLod {
    pub(crate) vertices: Vec<Vertex>,
    pub(crate) indices: Vec<u32>,
    pub(crate) skins: Vec<SkinVertexRecord>,
    pub(crate) morphs: Vec<MorphTarget>,
}

pub struct CookedMesh {
    vertices: Vec<Vertex>,
    shape_indices: Vec<u32>,
    render_indices: Vec<u32>,
    skin: Option<Vec<SkinVertexRecord>>,
    morphs: Vec<MorphTarget>,
    weights: [f32; 4],
    fingerprint: u64,
    center: Vec3,
    radius: f32,
    joint_bound: u32,
    clusters: Vec<Cluster>,
    lod_cluster_counts: [u32; 4],
    lod_errors: [f32; 4],
    lods: Vec<CookedLod>,
}

impl CookedMesh {
    pub fn cook(
        vertices: &[Vertex],
        indices: &[u32],
        skin: Option<&[SkinVertexRecord]>,
        morphs: &[MorphTarget],
        weights: [f32; 4],
    ) -> Self {
        Self::shape(vertices, indices);
        if let Some(skin) = skin {
            assert_eq!(
                vertices.len(),
                skin.len(),
                "a mesh of {} vertices holds {} skin weights",
                vertices.len(),
                skin.len(),
            );
            assert!(
                !skin.is_empty(),
                "a skinned mesh of no vertex names no geometry",
            );
        }
        Self::check_morphs(vertices, morphs);
        let (center, mut radius) = Self::bounds(vertices);
        let span = Self::morph_span(morphs, weights);
        radius += span;
        let (render_indices, mut clusters) = partition(vertices, indices, skin);
        for cluster in &mut clusters {
            cluster.radius += span;
        }
        let mut levels: Vec<Lod> = Vec::new();
        if indices.len() / 3 >= LOD_MIN_TRIANGLES {
            let mut current: Option<(Vec<Vertex>, Vec<u32>, Vec<SkinVertexRecord>)> = None;
            let mut error = 0.0f32;
            for level in 0..3u32 {
                let (source_vertices, source_indices, source_skins): (
                    &[Vertex],
                    &[u32],
                    Option<&[SkinVertexRecord]>,
                ) = match &current {
                    Some((held_vertices, held_indices, held_skins)) => (
                        held_vertices,
                        held_indices,
                        skin.map(|_| held_skins.as_slice()),
                    ),
                    None => (vertices, indices, skin),
                };
                let source_morphs: &[MorphTarget] = match levels.last() {
                    Some(previous) => &previous.morphs,
                    None => morphs,
                };
                let cells = LOD_CELLS / (1u32 << level) as f32;
                let Some(mut held) = simplify(
                    source_vertices,
                    source_indices,
                    center,
                    radius,
                    cells,
                    source_morphs,
                    source_skins,
                ) else {
                    break;
                };
                error += held.error;
                held.error = error;
                for cluster in &mut held.clusters {
                    cluster.radius += span;
                }
                current = Some((
                    held.vertices.clone(),
                    held.indices.clone(),
                    held.skins.clone(),
                ));
                levels.push(held);
            }
        }
        let level0_clusters = clusters.len() as u32;
        let mut lod_cluster_counts = [level0_clusters, 0, 0, 0];
        let mut lod_errors = [0.0, f32::MAX, f32::MAX, f32::MAX];
        let mut lods = Vec::with_capacity(levels.len());
        for (level, held) in levels.into_iter().enumerate() {
            let at = level + 1;
            lod_cluster_counts[at] = held.clusters.len() as u32;
            lod_errors[at] = held.error;
            clusters.extend(held.clusters.iter().copied());
            lods.push(CookedLod {
                vertices: held.vertices,
                indices: held.indices,
                skins: held.skins,
                morphs: held.morphs,
            });
        }
        Self {
            vertices: vertices.to_vec(),
            shape_indices: indices.to_vec(),
            render_indices,
            skin: skin.map(<[SkinVertexRecord]>::to_vec),
            morphs: morphs.to_vec(),
            weights,
            fingerprint: mesh_fingerprint(vertices, indices, skin, morphs, weights),
            center,
            radius,
            joint_bound: skin.map_or(0, joint_bound),
            clusters,
            lod_cluster_counts,
            lod_errors,
            lods,
        }
    }

    pub fn vertices(&self) -> &[Vertex] {
        &self.vertices
    }

    pub fn shape_indices(&self) -> &[u32] {
        &self.shape_indices
    }

    pub fn render_indices(&self) -> &[u32] {
        &self.render_indices
    }

    pub fn skin(&self) -> Option<&[SkinVertexRecord]> {
        self.skin.as_deref()
    }

    pub fn morphs(&self) -> &[MorphTarget] {
        &self.morphs
    }

    pub fn weights(&self) -> [f32; 4] {
        self.weights
    }

    pub fn fingerprint(&self) -> u64 {
        self.fingerprint
    }

    pub fn center(&self) -> Vec3 {
        self.center
    }

    pub fn radius(&self) -> f32 {
        self.radius
    }

    pub fn joint_bound(&self) -> u32 {
        self.joint_bound
    }

    pub fn lod_errors(&self) -> [f32; 4] {
        self.lod_errors
    }

    pub(crate) fn clusters(&self) -> &[Cluster] {
        &self.clusters
    }

    pub(crate) fn lod_cluster_counts(&self) -> [u32; 4] {
        self.lod_cluster_counts
    }

    pub(crate) fn lods(&self) -> &[CookedLod] {
        &self.lods
    }

    pub fn byte_size(&self) -> u64 {
        let vertices = self.vertices.len() * size_of::<Vertex>();
        let indices = (self.shape_indices.len() + self.render_indices.len()) * size_of::<u32>();
        let skin = self
            .skin
            .as_ref()
            .map_or(0, |skin| skin.len() * size_of::<SkinVertexRecord>());
        let morphs = self.morphs.iter().map(morph_bytes).sum::<usize>();
        let lods = self
            .lods
            .iter()
            .map(|lod| {
                lod.vertices.len() * size_of::<Vertex>()
                    + lod.indices.len() * size_of::<u32>()
                    + lod.skins.len() * size_of::<SkinVertexRecord>()
                    + lod.morphs.iter().map(morph_bytes).sum::<usize>()
            })
            .sum::<usize>();
        let clusters = self.clusters.len() * size_of::<Cluster>();
        (vertices + indices + skin + morphs + lods + clusters) as u64
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&BYTES_MAGIC);
        out.extend_from_slice(&BYTES_FORMAT.to_le_bytes());
        write_vertices(&mut out, &self.vertices);
        write_u32s(&mut out, &self.shape_indices);
        write_u32s(&mut out, &self.render_indices);
        match &self.skin {
            Some(skin) => {
                out.push(1);
                write_skins(&mut out, skin);
            }
            None => out.push(0),
        }
        write_morphs(&mut out, &self.morphs);
        for weight in self.weights {
            write_f32(&mut out, weight);
        }
        write_u64(&mut out, self.fingerprint);
        write_vec3(&mut out, self.center);
        write_f32(&mut out, self.radius);
        write_u32(&mut out, self.joint_bound);
        for count in self.lod_cluster_counts {
            write_u32(&mut out, count);
        }
        for error in self.lod_errors {
            write_f32(&mut out, error);
        }
        write_u32(&mut out, self.clusters.len() as u32);
        for cluster in &self.clusters {
            write_u32(&mut out, cluster.index_first);
            write_u32(&mut out, cluster.index_count);
            write_vec3(&mut out, cluster.center);
            write_f32(&mut out, cluster.radius);
            write_vec3(&mut out, cluster.axis);
            write_f32(&mut out, cluster.sin);
            for joint in cluster.joints {
                write_u32(&mut out, joint);
            }
            write_u32(&mut out, cluster.joint_count);
        }
        write_u32(&mut out, self.lods.len() as u32);
        for lod in &self.lods {
            write_vertices(&mut out, &lod.vertices);
            write_u32s(&mut out, &lod.indices);
            write_skins(&mut out, &lod.skins);
            write_morphs(&mut out, &lod.morphs);
        }
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let mut reader = Reader::new(bytes);
        if reader.take(BYTES_MAGIC.len())? != BYTES_MAGIC {
            return Err(String::from("the cooked mesh holds no magic"));
        }
        if reader.u32()? != BYTES_FORMAT {
            return Err(String::from("the cooked mesh holds another format"));
        }
        let vertices = read_vertices(&mut reader)?;
        let shape_indices = read_u32s(&mut reader)?;
        let render_indices = read_u32s(&mut reader)?;
        let skin = match reader.u8()? {
            0 => None,
            1 => Some(read_skins(&mut reader)?),
            other => {
                return Err(format!(
                    "the cooked mesh flags its skin with {other} outside the two states"
                ));
            }
        };
        let morphs = read_morphs(&mut reader, vertices.len())?;
        let weights = [reader.f32()?, reader.f32()?, reader.f32()?, reader.f32()?];
        let fingerprint = reader.u64()?;
        let center = Vec3::new(reader.f32()?, reader.f32()?, reader.f32()?);
        let radius = reader.f32()?;
        let joint_bound = reader.u32()?;
        let lod_cluster_counts = [reader.u32()?, reader.u32()?, reader.u32()?, reader.u32()?];
        let lod_errors = [reader.f32()?, reader.f32()?, reader.f32()?, reader.f32()?];
        let cluster_count = reader.count(size_of::<Cluster>())?;
        let mut clusters = Vec::with_capacity(cluster_count);
        for _ in 0..cluster_count {
            let index_first = reader.u32()?;
            let index_count = reader.u32()?;
            let center = Vec3::new(reader.f32()?, reader.f32()?, reader.f32()?);
            let radius = reader.f32()?;
            let axis = Vec3::new(reader.f32()?, reader.f32()?, reader.f32()?);
            let sin = reader.f32()?;
            let mut joints = [0u32; 8];
            for joint in &mut joints {
                *joint = reader.u32()?;
            }
            let joint_count = reader.u32()?;
            clusters.push(Cluster {
                index_first,
                index_count,
                center,
                radius,
                axis,
                sin,
                joints,
                joint_count,
            });
        }
        let lod_count = reader.u32()? as usize;
        if lod_count > 3 {
            return Err(format!(
                "the cooked mesh holds {lod_count} simplified levels above its three"
            ));
        }
        let mut lods = Vec::with_capacity(lod_count);
        for _ in 0..lod_count {
            let vertices = read_vertices(&mut reader)?;
            let indices = read_u32s(&mut reader)?;
            let skins = read_skins(&mut reader)?;
            let morphs = read_morphs(&mut reader, vertices.len())?;
            lods.push(CookedLod {
                vertices,
                indices,
                skins,
                morphs,
            });
        }
        if !reader.finished() {
            return Err(String::from("the cooked mesh trails bytes"));
        }
        let held = Self {
            vertices,
            shape_indices,
            render_indices,
            skin,
            morphs,
            weights,
            fingerprint,
            center,
            radius,
            joint_bound,
            clusters,
            lod_cluster_counts,
            lod_errors,
            lods,
        };
        held.verify()?;
        Ok(held)
    }

    fn verify(&self) -> Result<(), String> {
        Self::shape_result(&self.vertices, &self.shape_indices)?;
        Self::shape_result(&self.vertices, &self.render_indices)?;
        if let Some(skin) = &self.skin
            && skin.len() != self.vertices.len()
        {
            return Err(format!(
                "the cooked mesh of {} vertices holds {} skin weights",
                self.vertices.len(),
                skin.len()
            ));
        }
        Self::morphs_result(self.vertices.len(), &self.morphs)?;
        let mut offset = 0usize;
        for (level, count) in self.lod_cluster_counts.into_iter().enumerate() {
            if count as u64 + offset as u64 > self.clusters.len() as u64 {
                return Err(String::from("the cooked mesh clusters escape their levels"));
            }
            if count > 0 {
                let index_len = if level == 0 {
                    self.render_indices.len()
                } else {
                    self.lods
                        .get(level - 1)
                        .ok_or_else(|| {
                            String::from("the cooked mesh clusters name a missing level")
                        })?
                        .indices
                        .len()
                };
                for cluster in &self.clusters[offset..offset + count as usize] {
                    if cluster.index_count % 3 != 0
                        || (cluster.index_first as usize)
                            .saturating_add(cluster.index_count as usize)
                            > index_len
                    {
                        return Err(String::from(
                            "the cooked mesh cluster escapes its simplified indices",
                        ));
                    }
                }
            }
            offset += count as usize;
        }
        if offset != self.clusters.len() {
            return Err(String::from(
                "the cooked mesh holds clusters outside its levels",
            ));
        }
        for lod in &self.lods {
            if lod.vertices.is_empty() {
                return Err(String::from(
                    "the cooked mesh simplified level names no vertex",
                ));
            }
            Self::shape_result(&lod.vertices, &lod.indices)?;
            if !lod.skins.is_empty() && lod.skins.len() != lod.vertices.len() {
                return Err(format!(
                    "the cooked mesh simplified level of {} vertices holds {} skin weights",
                    lod.vertices.len(),
                    lod.skins.len()
                ));
            }
            Self::morphs_result(lod.vertices.len(), &lod.morphs)?;
        }
        Ok(())
    }

    fn shape(vertices: &[Vertex], indices: &[u32]) {
        if let Err(message) = Self::shape_result(vertices, indices) {
            panic!("{message}");
        }
    }

    fn shape_result(vertices: &[Vertex], indices: &[u32]) -> Result<(), String> {
        if vertices.is_empty() {
            return Err(String::from("a mesh of no vertex names no geometry"));
        }
        if indices.is_empty() {
            return Err(String::from("a mesh of no index names no geometry"));
        }
        if !indices.len().is_multiple_of(3) {
            return Err(format!(
                "a mesh of {} indices does not hold whole triangles",
                indices.len()
            ));
        }
        if indices
            .iter()
            .any(|index| (*index as usize) >= vertices.len())
        {
            return Err(format!(
                "a mesh indexes a vertex beyond the {} it holds",
                vertices.len()
            ));
        }
        Ok(())
    }

    fn check_morphs(vertices: &[Vertex], morphs: &[MorphTarget]) {
        if let Err(message) = Self::morphs_result(vertices.len(), morphs) {
            panic!("{message}");
        }
    }

    fn morphs_result(vertices: usize, morphs: &[MorphTarget]) -> Result<(), String> {
        if morphs.len() > 4 {
            return Err(format!(
                "a mesh holds {} morph targets where at most 4 stand",
                morphs.len()
            ));
        }
        for target in morphs {
            if target.positions.len() != vertices {
                return Err(format!(
                    "a morph target holds {} positions for {vertices} vertices",
                    target.positions.len()
                ));
            }
            if target.normals.len() != vertices {
                return Err(format!(
                    "a morph target holds {} normals for {vertices} vertices",
                    target.normals.len()
                ));
            }
            if !target.tangents.is_empty() && target.tangents.len() != vertices {
                return Err(format!(
                    "a morph target holds {} tangents for {vertices} vertices",
                    target.tangents.len()
                ));
            }
            if target
                .positions
                .iter()
                .chain(target.normals.iter())
                .any(|delta| delta.iter().any(|value| !value.is_finite()))
            {
                return Err(String::from(
                    "a morph target holds a delta of no finite number",
                ));
            }
        }
        Ok(())
    }

    fn bounds(vertices: &[Vertex]) -> (Vec3, f32) {
        let points = vertices
            .iter()
            .map(|vertex| Vec3::from_array(vertex.position))
            .collect::<Vec<_>>();
        let center = Aabb::from_points(&points).center();
        let radius = points
            .iter()
            .map(|point| point.distance(center))
            .fold(0.0, f32::max);
        (center, radius)
    }

    fn morph_span(morphs: &[MorphTarget], weights: [f32; 4]) -> f32 {
        let mut span = 0.0f32;
        for (at, target) in morphs.iter().enumerate() {
            let peak = target
                .positions
                .iter()
                .map(|delta| Vec3::from_array(*delta).length())
                .fold(0.0f32, f32::max);
            span += peak * (weights[at].abs() * 2.0).max(1.0);
        }
        span
    }
}

struct Lod {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
    skins: Vec<SkinVertexRecord>,
    error: f32,
    clusters: Vec<Cluster>,
    morphs: Vec<MorphTarget>,
}

fn morph_bytes(target: &MorphTarget) -> usize {
    target.positions.len() * size_of::<[f32; 3]>()
        + target.normals.len() * size_of::<[f32; 3]>()
        + target.tangents.len() * size_of::<[f32; 4]>()
}

fn morton_key(point: Vec3, low: Vec3, span: Vec3) -> u64 {
    fn spread(mut value: u64) -> u64 {
        value &= 0x3FF;
        let mut out = 0u64;
        for bit in 0..10 {
            out |= ((value >> bit) & 1) << (bit * 3);
        }
        out
    }
    let quantized = |axis: usize| -> u64 {
        let fraction = ((point.to_array()[axis] - low.to_array()[axis])
            / span.to_array()[axis].max(1e-12))
        .clamp(0.0, 1.0);
        (fraction * 1023.0) as u64
    };
    spread(quantized(0)) | (spread(quantized(1)) << 1) | (spread(quantized(2)) << 2)
}

fn partition(
    vertices: &[Vertex],
    indices: &[u32],
    skin: Option<&[SkinVertexRecord]>,
) -> (Vec<u32>, Vec<Cluster>) {
    let triangles = indices.len() / 3;
    if triangles == 0 {
        return (Vec::new(), Vec::new());
    }
    let points: Vec<Vec3> = vertices
        .iter()
        .map(|vertex| Vec3::from_array(vertex.position))
        .collect();
    let low = points
        .iter()
        .fold(Vec3::splat(f32::INFINITY), |held, point| held.min(*point));
    let high = points
        .iter()
        .fold(Vec3::splat(f32::NEG_INFINITY), |held, point| {
            held.max(*point)
        });
    let span = high - low;
    let mut order: Vec<u32> = (0..triangles as u32).collect();
    order.sort_by_key(|&triangle| {
        let base = triangle as usize * 3;
        let centroid = (points[indices[base] as usize]
            + points[indices[base + 1] as usize]
            + points[indices[base + 2] as usize])
            * (1.0 / 3.0);
        morton_key(centroid, low, span)
    });
    let mut ordered: Vec<u32> = Vec::with_capacity(indices.len());
    for triangle in &order {
        let base = *triangle as usize * 3;
        ordered.extend_from_slice(&indices[base..base + 3]);
    }
    let mut clusters: Vec<Cluster> = Vec::new();
    let mut first_triangle = 0u32;
    for chunk in order.chunks(CLUSTER_TRIANGLES) {
        let mut members: Vec<u32> = chunk
            .iter()
            .flat_map(|triangle| {
                let base = *triangle as usize * 3;
                [indices[base], indices[base + 1], indices[base + 2]]
            })
            .collect();
        members.sort_unstable();
        members.dedup();
        let mut chunk_low = Vec3::splat(f32::INFINITY);
        let mut chunk_high = Vec3::splat(f32::NEG_INFINITY);
        for member in &members {
            chunk_low = chunk_low.min(points[*member as usize]);
            chunk_high = chunk_high.max(points[*member as usize]);
        }
        let center = (chunk_low + chunk_high) * 0.5;
        let radius = members
            .iter()
            .map(|member| points[*member as usize].distance(center))
            .fold(0.0, f32::max);
        let mut normal_sum = Vec3::ZERO;
        let mut normal_total = 0.0f32;
        for triangle in chunk {
            let base = *triangle as usize * 3;
            let a = points[indices[base] as usize];
            let b = points[indices[base + 1] as usize];
            let c = points[indices[base + 2] as usize];
            let normal = (b - a).cross(c - a);
            normal_sum += normal;
            normal_total += normal.length();
        }
        let (axis, sin) = if normal_total < 1e-12 || normal_sum.length() < 1e-12 {
            (Vec3::Z, 1.0)
        } else {
            let cos = (normal_sum.length() / normal_total).clamp(0.0, 1.0);
            (normal_sum.normalize(), (1.0 - cos * cos).sqrt())
        };
        let (joints, joint_count) = match skin {
            Some(skin) => {
                let mut set: Vec<u32> = Vec::new();
                for member in &members {
                    let held = &skin[*member as usize];
                    for (joint, weight) in [
                        (held.joints.x, held.weights.x),
                        (held.joints.y, held.weights.y),
                        (held.joints.z, held.weights.z),
                        (held.joints.w, held.weights.w),
                    ] {
                        if weight > 0.0 && !set.contains(&joint) {
                            set.push(joint);
                        }
                    }
                }
                set.sort_unstable();
                let mut stored = [0u32; 8];
                for (at, joint) in set.iter().take(8).enumerate() {
                    stored[at] = *joint;
                }
                (stored, set.len().min(9) as u32)
            }
            None => ([0; 8], 0),
        };
        clusters.push(Cluster {
            index_first: first_triangle * 3,
            index_count: chunk.len() as u32 * 3,
            center,
            radius,
            axis,
            sin,
            joints,
            joint_count,
        });
        first_triangle += chunk.len() as u32;
    }
    (ordered, clusters)
}

fn simplify(
    vertices: &[Vertex],
    indices: &[u32],
    center: Vec3,
    radius: f32,
    cells: f32,
    morphs: &[MorphTarget],
    skin: Option<&[SkinVertexRecord]>,
) -> Option<Lod> {
    if radius <= 0.0 || !radius.is_finite() {
        return None;
    }
    if let Some(skins) = skin {
        assert_eq!(
            skins.len(),
            vertices.len(),
            "a mesh of {} vertices holds {} skin weights",
            vertices.len(),
            skins.len()
        );
    }
    let cell = 2.0 * radius / cells;
    if cell <= 0.0 || !cell.is_finite() {
        return None;
    }
    struct Accum {
        position: Vec3,
        normal: Vec3,
        uv: [f32; 2],
        uv1: [f32; 2],
        color: [f32; 4],
        tangent: Vec3,
        tangent_w: f32,
        count: u32,
        morph_positions: Vec<Vec3>,
        morph_normals: Vec<Vec3>,
        morph_tangents: Vec<[f32; 4]>,
        skin: Vec<(u32, f32)>,
    }
    let mut cells: HashMap<(i32, i32, i32), usize> = HashMap::new();
    let mut collapsed: Vec<Accum> = Vec::new();
    let mut remap: Vec<u32> = Vec::with_capacity(vertices.len());
    let mut error = 0.0f32;
    for (source, vertex) in vertices.iter().enumerate() {
        let point = Vec3::from_array(vertex.position);
        let key = (
            ((point.x - center.x) / cell).floor() as i32,
            ((point.y - center.y) / cell).floor() as i32,
            ((point.z - center.z) / cell).floor() as i32,
        );
        let at = *cells.entry(key).or_insert_with(|| {
            collapsed.push(Accum {
                position: Vec3::ZERO,
                normal: Vec3::ZERO,
                uv: [0.0, 0.0],
                uv1: [0.0, 0.0],
                color: [0.0; 4],
                tangent: Vec3::ZERO,
                tangent_w: 0.0,
                count: 0,
                morph_positions: vec![Vec3::ZERO; morphs.len()],
                morph_normals: vec![Vec3::ZERO; morphs.len()],
                morph_tangents: vec![[0.0; 4]; morphs.len()],
                skin: Vec::new(),
            });
            collapsed.len() - 1
        });
        let held = &mut collapsed[at];
        held.position += point;
        held.normal += Vec3::from_array(vertex.normal);
        held.uv[0] += vertex.uv[0];
        held.uv[1] += vertex.uv[1];
        held.uv1[0] += vertex.uv1[0];
        held.uv1[1] += vertex.uv1[1];
        for channel in 0..4 {
            held.color[channel] += vertex.color[channel];
        }
        held.tangent += Vec3::new(vertex.tangent[0], vertex.tangent[1], vertex.tangent[2]);
        held.tangent_w += vertex.tangent[3];
        held.count += 1;
        if let Some(skins) = skin {
            let record = &skins[source];
            let joints = [
                record.joints.x,
                record.joints.y,
                record.joints.z,
                record.joints.w,
            ];
            let weights = [
                record.weights.x,
                record.weights.y,
                record.weights.z,
                record.weights.w,
            ];
            for (joint, weight) in joints.into_iter().zip(weights) {
                if weight > 0.0 {
                    match held
                        .skin
                        .iter_mut()
                        .find(|(held_joint, _)| *held_joint == joint)
                    {
                        Some(slot) => slot.1 += weight,
                        None => held.skin.push((joint, weight)),
                    }
                }
            }
        }
        for (target, held_morph) in morphs.iter().enumerate() {
            held.morph_positions[target] += Vec3::from_array(held_morph.positions[source]);
            held.morph_normals[target] += Vec3::from_array(held_morph.normals[source]);
            let delta = held_morph.tangents.get(source).copied().unwrap_or([0.0; 4]);
            for (held_channel, delta_channel) in held.morph_tangents[target].iter_mut().zip(delta) {
                *held_channel += delta_channel;
            }
        }
        remap.push(at as u32);
    }
    let mut simplified: Vec<Vertex> = Vec::with_capacity(collapsed.len());
    for held in &collapsed {
        let count = held.count.max(1) as f32;
        let normal = held.normal / count;
        let normal = if normal.length() > 1e-12 {
            normal.normalize()
        } else {
            Vec3::Y
        };
        let tangent = held.tangent / count;
        let tangent = if tangent.length_squared() > 0.000001 {
            let unit = tangent.normalize();
            [
                unit.x,
                unit.y,
                unit.z,
                if held.tangent_w < 0.0 { -1.0 } else { 1.0 },
            ]
        } else {
            [0.0; 4]
        };
        simplified.push(Vertex {
            position: (held.position / count).to_array(),
            normal: normal.to_array(),
            uv: [held.uv[0] / count, held.uv[1] / count],
            uv1: [held.uv1[0] / count, held.uv1[1] / count],
            color: [
                (held.color[0] / count).clamp(0.0, 1.0),
                (held.color[1] / count).clamp(0.0, 1.0),
                (held.color[2] / count).clamp(0.0, 1.0),
                (held.color[3] / count).clamp(0.0, 1.0),
            ],
            tangent,
        });
    }
    for (vertex, mapped) in vertices.iter().zip(remap.iter()) {
        let point = Vec3::from_array(vertex.position);
        let representative = Vec3::from_array(simplified[*mapped as usize].position);
        error = error.max(point.distance(representative));
    }
    let mut kept: Vec<u32> = Vec::new();
    let mut used = vec![false; simplified.len()];
    for triangle in indices.as_chunks::<3>().0 {
        let mapped = [
            remap[triangle[0] as usize],
            remap[triangle[1] as usize],
            remap[triangle[2] as usize],
        ];
        if mapped[0] == mapped[1] || mapped[1] == mapped[2] || mapped[0] == mapped[2] {
            continue;
        }
        for slot in mapped {
            used[slot as usize] = true;
        }
        kept.extend_from_slice(&mapped);
    }
    if kept.is_empty() || kept.len() >= indices.len() {
        return None;
    }
    let mut compacted: Vec<Vertex> = Vec::new();
    let mut renumbered = vec![u32::MAX; simplified.len()];
    for (slot, vertex) in simplified.iter().enumerate() {
        if used[slot] {
            renumbered[slot] = compacted.len() as u32;
            compacted.push(*vertex);
        }
    }
    let kept: Vec<u32> = kept.iter().map(|slot| renumbered[*slot as usize]).collect();
    let (ordered, clusters) = partition(&compacted, &kept, None);
    let mut simplified_morphs: Vec<MorphTarget> = morphs
        .iter()
        .map(|_| MorphTarget {
            positions: Vec::new(),
            normals: Vec::new(),
            tangents: Vec::new(),
        })
        .collect();
    for slot in 0..collapsed.len() {
        if !used[slot] {
            continue;
        }
        let count = collapsed[slot].count.max(1) as f32;
        for (target_index, simplified) in simplified_morphs.iter_mut().enumerate() {
            simplified
                .positions
                .push((collapsed[slot].morph_positions[target_index] / count).to_array());
            simplified
                .normals
                .push((collapsed[slot].morph_normals[target_index] / count).to_array());
            let averaged = collapsed[slot].morph_tangents[target_index];
            simplified.tangents.push([
                averaged[0] / count,
                averaged[1] / count,
                averaged[2] / count,
                averaged[3] / count,
            ]);
        }
    }
    let skins: Vec<SkinVertexRecord> = if skin.is_some() {
        (0..collapsed.len())
            .filter(|slot| used[*slot])
            .map(|slot| {
                let mut ranked = collapsed[slot].skin.clone();
                ranked.sort_by(|first, second| {
                    second
                        .1
                        .total_cmp(&first.1)
                        .then_with(|| first.0.cmp(&second.0))
                });
                let total: f32 = ranked.iter().take(4).map(|(_, weight)| *weight).sum();
                let mut joints = [0u32; 4];
                let mut weights = [0.0f32; 4];
                if total > 0.0 {
                    for (at, (joint, weight)) in ranked.iter().take(4).enumerate() {
                        joints[at] = *joint;
                        weights[at] = *weight / total;
                    }
                } else {
                    weights[0] = 1.0;
                }
                SkinVertexRecord::new(joints, weights)
            })
            .collect()
    } else {
        Vec::new()
    };
    Some(Lod {
        vertices: compacted,
        indices: ordered,
        skins,
        error,
        clusters,
        morphs: simplified_morphs,
    })
}

fn joint_bound(skin: &[SkinVertexRecord]) -> u32 {
    let mut bound = 0;
    for held in skin {
        let joints = [
            (held.joints.x, held.weights.x),
            (held.joints.y, held.weights.y),
            (held.joints.z, held.weights.z),
            (held.joints.w, held.weights.w),
        ];
        for (joint, weight) in joints {
            if weight > 0.0 {
                bound = bound.max(joint + 1);
            }
        }
    }
    bound
}

pub(crate) fn mesh_fingerprint(
    vertices: &[Vertex],
    indices: &[u32],
    skin: Option<&[SkinVertexRecord]>,
    morphs: &[MorphTarget],
    weights: [f32; 4],
) -> u64 {
    let mut state = StateHasher::new();
    state.feed_u64(vertices.len() as u64);
    state.feed_bytes(bytemuck::cast_slice(vertices));
    state.feed_u64(indices.len() as u64);
    state.feed_bytes(bytemuck::cast_slice(indices));
    match skin {
        Some(skin) => {
            state.feed_bool(true);
            state.feed_u64(skin.len() as u64);
            state.feed_bytes(bytemuck::cast_slice(skin));
        }
        None => state.feed_bool(false),
    }
    state.feed_u64(morphs.len() as u64);
    for target in morphs {
        state.feed_u64(target.positions.len() as u64);
        state.feed_bytes(bytemuck::cast_slice(&target.positions));
        state.feed_u64(target.normals.len() as u64);
        state.feed_bytes(bytemuck::cast_slice(&target.normals));
        state.feed_u64(target.tangents.len() as u64);
        state.feed_bytes(bytemuck::cast_slice(&target.tangents));
    }
    for weight in weights {
        state.feed_f32(weight);
    }
    state.finish()
}

fn write_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn write_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn write_f32(out: &mut Vec<u8>, value: f32) {
    write_u32(out, value.to_bits());
}

fn write_vec3(out: &mut Vec<u8>, value: Vec3) {
    write_f32(out, value.x);
    write_f32(out, value.y);
    write_f32(out, value.z);
}

fn write_u32s(out: &mut Vec<u8>, values: &[u32]) {
    write_u32(out, values.len() as u32);
    for value in values {
        write_u32(out, *value);
    }
}

fn write_vertices(out: &mut Vec<u8>, values: &[Vertex]) {
    write_u32(out, values.len() as u32);
    out.extend_from_slice(bytemuck::cast_slice(values));
}

fn write_skins(out: &mut Vec<u8>, values: &[SkinVertexRecord]) {
    write_u32(out, values.len() as u32);
    out.extend_from_slice(bytemuck::cast_slice(values));
}

fn write_f32_triples(out: &mut Vec<u8>, values: &[[f32; 3]]) {
    write_u32(out, values.len() as u32);
    for value in values {
        for channel in value {
            write_f32(out, *channel);
        }
    }
}

fn write_f32_quads(out: &mut Vec<u8>, values: &[[f32; 4]]) {
    write_u32(out, values.len() as u32);
    for value in values {
        for channel in value {
            write_f32(out, *channel);
        }
    }
}

fn write_morphs(out: &mut Vec<u8>, values: &[MorphTarget]) {
    write_u32(out, values.len() as u32);
    for target in values {
        write_f32_triples(out, &target.positions);
        write_f32_triples(out, &target.normals);
        write_f32_quads(out, &target.tangents);
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    fn finished(&self) -> bool {
        self.at == self.bytes.len()
    }

    fn remaining(&self) -> usize {
        self.bytes.len() - self.at
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], String> {
        if len > self.remaining() {
            return Err(String::from("the cooked mesh ends before its fields"));
        }
        let held = &self.bytes[self.at..self.at + len];
        self.at += len;
        Ok(held)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, String> {
        let bytes: [u8; 4] = self
            .take(4)?
            .try_into()
            .expect("four bytes hold a whole number");
        Ok(u32::from_le_bytes(bytes))
    }

    fn u64(&mut self) -> Result<u64, String> {
        let bytes: [u8; 8] = self
            .take(8)?
            .try_into()
            .expect("eight bytes hold a whole number");
        Ok(u64::from_le_bytes(bytes))
    }

    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_bits(self.u32()?))
    }

    fn count(&mut self, unit: usize) -> Result<usize, String> {
        let count = self.u32()? as usize;
        if count > self.remaining() / unit.max(1) {
            return Err(String::from(
                "the cooked mesh names more entries than its bytes hold",
            ));
        }
        Ok(count)
    }

    fn pod<T: bytemuck::Pod>(&mut self) -> Result<Vec<T>, String> {
        let count = self.count(size_of::<T>())?;
        let bytes = self.take(count * size_of::<T>())?;
        let mut values = Vec::with_capacity(count);
        let size = size_of::<T>();
        for at in (0..bytes.len()).step_by(size) {
            values.push(bytemuck::pod_read_unaligned::<T>(&bytes[at..at + size]));
        }
        Ok(values)
    }
}

fn read_u32s(reader: &mut Reader<'_>) -> Result<Vec<u32>, String> {
    reader.pod()
}

fn read_vertices(reader: &mut Reader<'_>) -> Result<Vec<Vertex>, String> {
    reader.pod()
}

fn read_skins(reader: &mut Reader<'_>) -> Result<Vec<SkinVertexRecord>, String> {
    reader.pod()
}

fn read_f32_triples(reader: &mut Reader<'_>) -> Result<Vec<[f32; 3]>, String> {
    let count = reader.count(size_of::<[f32; 3]>())?;
    let mut values = Vec::with_capacity(count);
    for _ in 0..count {
        values.push([reader.f32()?, reader.f32()?, reader.f32()?]);
    }
    Ok(values)
}

fn read_f32_quads(reader: &mut Reader<'_>) -> Result<Vec<[f32; 4]>, String> {
    let count = reader.count(size_of::<[f32; 4]>())?;
    let mut values = Vec::with_capacity(count);
    for _ in 0..count {
        values.push([reader.f32()?, reader.f32()?, reader.f32()?, reader.f32()?]);
    }
    Ok(values)
}

fn read_morphs(reader: &mut Reader<'_>, vertices: usize) -> Result<Vec<MorphTarget>, String> {
    let count = reader.u32()? as usize;
    if count > 4 {
        return Err(format!(
            "the cooked mesh holds {count} morph targets above its four"
        ));
    }
    let mut values = Vec::with_capacity(count);
    for _ in 0..count {
        let positions = read_f32_triples(reader)?;
        let normals = read_f32_triples(reader)?;
        let tangents = read_f32_quads(reader)?;
        if positions.len() != vertices || normals.len() != vertices {
            return Err(format!(
                "a cooked morph target holds {} positions and {} normals for {vertices} vertices",
                positions.len(),
                normals.len()
            ));
        }
        values.push(MorphTarget {
            positions,
            normals,
            tangents,
        });
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(cells: u32) -> (Vec<Vertex>, Vec<u32>) {
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        for y in 0..cells {
            for x in 0..cells {
                let corners = [
                    (x as f32, y as f32),
                    (x as f32, (y + 1) as f32),
                    ((x + 1) as f32, (y + 1) as f32),
                    ((x + 1) as f32, y as f32),
                ];
                let base = vertices.len() as u32;
                for (px, py) in corners {
                    vertices.push(Vertex {
                        position: [px - cells as f32 * 0.5, 0.0, py - cells as f32 * 0.5],
                        normal: [0.0, 1.0, 0.0],
                        uv: [px / cells as f32, py / cells as f32],
                        uv1: [0.0, 0.0],
                        color: [1.0, 1.0, 1.0, 1.0],
                        tangent: [0.0; 4],
                    });
                }
                indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
            }
        }
        (vertices, indices)
    }

    #[test]
    fn mesh_fingerprint_tracks_every_geometry_input() {
        let (vertices, indices) = grid(2);
        let skin = vec![SkinVertexRecord::new([0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]); vertices.len()];
        let morph = || MorphTarget {
            positions: vec![[0.0, 0.0, 0.0]; vertices.len()],
            normals: vec![[0.0, 0.0, 0.0]; vertices.len()],
            tangents: vec![[0.0, 0.0, 0.0, 0.0]; vertices.len()],
        };
        let base = mesh_fingerprint(&vertices, &indices, None, &[], [0.0; 4]);
        assert_eq!(
            base,
            mesh_fingerprint(&vertices, &indices, None, &[], [0.0; 4])
        );
        let mut moved = vertices.clone();
        moved[0].position[0] += 0.25;
        assert_ne!(
            base,
            mesh_fingerprint(&moved, &indices, None, &[], [0.0; 4]),
            "vertices"
        );
        let mut reordered = indices.clone();
        reordered.swap(0, 1);
        assert_ne!(
            base,
            mesh_fingerprint(&vertices, &reordered, None, &[], [0.0; 4]),
            "indices"
        );
        let skinned = mesh_fingerprint(&vertices, &indices, Some(&skin), &[], [0.0; 4]);
        assert_ne!(base, skinned, "skin");
        let mut weight = skin.clone();
        weight[0] = SkinVertexRecord::new([1, 0, 0, 0], [0.5, 0.5, 0.0, 0.0]);
        assert_ne!(
            skinned,
            mesh_fingerprint(&vertices, &indices, Some(&weight), &[], [0.0; 4]),
            "skin weights"
        );
        let mut target = morph();
        let morphed = mesh_fingerprint(&vertices, &indices, None, &[target.clone()], [0.0; 4]);
        assert_ne!(base, morphed, "morph target");
        target.positions[0][1] += 0.25;
        assert_ne!(
            morphed,
            mesh_fingerprint(&vertices, &indices, None, &[target.clone()], [0.0; 4]),
            "morph positions"
        );
        target.normals[0][1] += 0.25;
        assert_ne!(
            morphed,
            mesh_fingerprint(&vertices, &indices, None, &[target.clone()], [0.0; 4]),
            "morph normals"
        );
        target.tangents[0][0] += 0.25;
        assert_ne!(
            morphed,
            mesh_fingerprint(&vertices, &indices, None, &[target.clone()], [0.0; 4]),
            "morph tangents"
        );
        assert_ne!(
            morphed,
            mesh_fingerprint(&vertices, &indices, None, &[target], [1.0, 0.0, 0.0, 0.0]),
            "morph weights"
        );
    }

    #[test]
    fn partition_covers_every_triangle_once_in_bounded_clusters() {
        let (vertices, indices) = grid(20);
        let (ordered, clusters) = partition(&vertices, &indices, None);
        assert_eq!(ordered.len(), indices.len());
        let mut sorted_ordered = ordered.clone();
        let mut sorted_plain = indices.clone();
        sorted_ordered.sort_unstable();
        sorted_plain.sort_unstable();
        assert_eq!(sorted_ordered, sorted_plain);
        assert_eq!(clusters.len(), 800_usize.div_ceil(CLUSTER_TRIANGLES));
        let mut covered = 0u32;
        for cluster in &clusters {
            assert!(cluster.index_count as usize <= CLUSTER_TRIANGLES * 3);
            assert_eq!(cluster.index_first, covered);
            assert!(cluster.radius > 0.0);
            assert!((0.0..=1.0).contains(&cluster.sin));
            covered += cluster.index_count;
        }
        assert_eq!(covered as usize, indices.len());
    }

    #[test]
    fn simplification_reduces_and_bounds_its_error() {
        let (vertices, indices) = grid(30);
        let (center, radius) = CookedMesh::bounds(&vertices);
        let lod = simplify(&vertices, &indices, center, radius, LOD_CELLS, &[], None)
            .expect("a grid simplifies");
        assert!(lod.indices.len() < indices.len());
        assert!(lod.vertices.len() < vertices.len());
        let cell = 2.0 * radius / LOD_CELLS;
        assert!(
            lod.error > 0.0 && lod.error < cell * 1.8,
            "error {}",
            lod.error
        );
        let covered: u32 = lod.clusters.iter().map(|cluster| cluster.index_count).sum();
        assert_eq!(covered as usize, lod.indices.len());
    }

    #[test]
    fn rigid_simplification_chains_without_skins() {
        let (vertices, indices) = grid(30);
        let (center, radius) = CookedMesh::bounds(&vertices);
        let mut current = (vertices, indices);
        for level in 0..3u32 {
            let cells = LOD_CELLS / (1u32 << level) as f32;
            let held = simplify(&current.0, &current.1, center, radius, cells, &[], None)
                .expect("a rigid level simplifies");
            assert!(held.skins.is_empty(), "a rigid level holds no skin weights");
            current = (held.vertices, held.indices);
        }
        assert!(!current.1.is_empty(), "chained levels keep triangles");
    }

    #[test]
    fn skinned_simplification_keeps_normalized_influences() {
        let (vertices, indices) = grid(30);
        let skins: Vec<SkinVertexRecord> = vertices
            .iter()
            .enumerate()
            .map(|(at, _)| {
                if at % 2 == 0 {
                    SkinVertexRecord::new([1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0])
                } else {
                    SkinVertexRecord::new([0, 1, 0, 0], [0.5, 0.5, 0.0, 0.0])
                }
            })
            .collect();
        let (center, radius) = CookedMesh::bounds(&vertices);
        let lod = simplify(
            &vertices,
            &indices,
            center,
            radius,
            LOD_CELLS,
            &[],
            Some(&skins),
        )
        .expect("a skinned grid simplifies");
        assert_eq!(lod.skins.len(), lod.vertices.len());
        for skin in &lod.skins {
            let total = skin.weights.x + skin.weights.y + skin.weights.z + skin.weights.w;
            assert!((total - 1.0).abs() < 1e-5, "weights sum to {total}");
            assert!(skin.joints.x <= 1 && skin.joints.y <= 1);
        }
    }

    #[test]
    fn cooked_mesh_bytes_roundtrip_every_part() {
        let (vertices, indices) = grid(30);
        let skins: Vec<SkinVertexRecord> = vertices
            .iter()
            .enumerate()
            .map(|(at, _)| SkinVertexRecord::new([at as u32 % 2, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]))
            .collect();
        let morphs = vec![MorphTarget {
            positions: vertices.iter().map(|vertex| vertex.position).collect(),
            normals: vec![[0.0, 0.5, 0.0]; vertices.len()],
            tangents: vec![[1.0, 0.0, 0.0, 1.0]; vertices.len()],
        }];
        let cooked = CookedMesh::cook(
            &vertices,
            &indices,
            Some(&skins),
            &morphs,
            [0.25, 0.0, 0.0, 0.0],
        );
        assert!(!cooked.lods().is_empty());
        let bytes = cooked.to_bytes();
        let decoded = CookedMesh::from_bytes(&bytes).expect("cooked mesh bytes decode");
        assert_eq!(decoded.to_bytes(), bytes);
        assert_eq!(decoded.fingerprint(), cooked.fingerprint());
        assert_eq!(decoded.clusters(), cooked.clusters());
        assert_eq!(decoded.lod_cluster_counts(), cooked.lod_cluster_counts());
        assert_eq!(decoded.lod_errors(), cooked.lod_errors());
        let mut corrupt = bytes.clone();
        let at = corrupt.len() / 2;
        corrupt[at] ^= 0xFF;
        assert!(CookedMesh::from_bytes(&corrupt).is_err());
        assert!(CookedMesh::from_bytes(&bytes[..bytes.len() - 1]).is_err());
    }

    #[test]
    fn cooked_mesh_keeps_fingerprint_center_radius_and_lods() {
        let (vertices, indices) = grid(30);
        let cooked = CookedMesh::cook(&vertices, &indices, None, &[], [0.0; 4]);
        assert_eq!(
            cooked.fingerprint(),
            mesh_fingerprint(&vertices, &indices, None, &[], [0.0; 4])
        );
        let (center, radius) = CookedMesh::bounds(&vertices);
        assert_eq!(cooked.center(), center);
        assert_eq!(cooked.radius(), radius);
        let level0 = cooked.lod_cluster_counts()[0] as usize;
        let simplified = cooked.lod_cluster_counts()[1..]
            .iter()
            .map(|count| *count as usize)
            .sum::<usize>();
        assert_eq!(cooked.clusters().len(), level0 + simplified);
        assert_eq!(cooked.lod_errors()[0], 0.0);
        assert!(cooked.lod_errors()[1] > 0.0);
        assert_eq!(cooked.lods().len(), 3);
    }
}
