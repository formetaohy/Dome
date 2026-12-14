struct View {
    clip0: vec4<f32>,
    clip1: vec4<f32>,
    clip2: vec4<f32>,
    clip3: vec4<f32>,
    plane0: vec4<f32>,
    plane1: vec4<f32>,
    plane2: vec4<f32>,
    plane3: vec4<f32>,
    plane4: vec4<f32>,
    plane5: vec4<f32>,
    instances: u32,
    hzb_levels: u32,
    view_width: f32,
    view_height: f32,
    eye: vec4<f32>,
    forward: vec4<f32>,
    near: f32,
    far: f32,
    tan_vertical: f32,
    vertical: f32,
    palette_base: u32,
    occluder: f32,
    cluster_x: u32,
    cluster_y: u32,
    point_lights: u32,
    cluster_offset: u32,
    highlight: u32,
    frame: u32,
};

struct Instance {
    model0: vec4<f32>,
    model1: vec4<f32>,
    model2: vec4<f32>,
    model3: vec4<f32>,
    previous0: vec4<f32>,
    previous1: vec4<f32>,
    previous2: vec4<f32>,
    previous3: vec4<f32>,
    normal0: vec4<f32>,
    normal1: vec4<f32>,
    normal2: vec4<f32>,
    tint: vec4<f32>,
    bounds: vec4<f32>,
    batch: u32,
    entity: u32,
    material: u32,
    palette: u32,
    joints: u32,
    vertex: u32,
    skin: u32,
    mirrored: u32,
    blended: u32,
    lod_batches: vec4<u32>,
    lod_errors: vec4<f32>,
    morph_bases: vec4<u32>,
    morph_count: u32,
    morph_weights: vec4<f32>,
    lod_firsts: vec4<u32>,
    lod_counts: vec4<u32>,
    lod_skin_firsts: vec4<u32>,
};

struct PackedVertex {
    position_x: f32,
    position_y: f32,
    position_z: f32,
    normal: u32,
    uv: u32,
    uv1: u32,
    tangent: u32,
    color: u32,
    tangent_sign: u32,
};

struct PackedSkin {
    joints_lo: u32,
    joints_hi: u32,
    weights: u32,
};

struct PackedMorph {
    position: vec4<f32>,
    normal: vec4<f32>,
    tangent: vec4<f32>,
};

struct Joint {
    col0: vec4<f32>,
    col1: vec4<f32>,
    col2: vec4<f32>,
    col3: vec4<f32>,
};

struct DebugLine {
    start: vec4<f32>,
    end: vec4<f32>,
    color: vec4<f32>,
};

struct MaterialTexture {
    image: u32,
    sampler: u32,
    coordinate: u32,
    pad0: u32,
    placement: vec4<f32>,
    rotation: vec4<f32>,
};

struct Batch {
    index_count: u32,
    base: u32,
    first_index: u32,
    base_vertex: u32,
    position: u32,
    next: u32,
    bounds: vec4<f32>,
    cone: vec4<f32>,
    skin_joints_lo: vec4<u32>,
    skin_joints_hi: vec4<u32>,
    skin_count: u32,
};

struct HzbSource {
    rect: vec4<f32>,
    vertical: f32,
};

struct Material {
    base_color: vec4<f32>,
    emissive: vec4<f32>,
    base_color_texture: MaterialTexture,
    metallic_roughness_texture: MaterialTexture,
    normal_texture: MaterialTexture,
    occlusion_texture: MaterialTexture,
    emissive_texture: MaterialTexture,
    specular_texture: MaterialTexture,
    clearcoat_texture: MaterialTexture,
    clearcoat_roughness_texture: MaterialTexture,
    clearcoat_normal_texture: MaterialTexture,
    sheen_color_texture: MaterialTexture,
    sheen_roughness_texture: MaterialTexture,
    anisotropy_texture: MaterialTexture,
    iridescence_texture: MaterialTexture,
    iridescence_thickness_texture: MaterialTexture,
    metallic: f32,
    roughness: f32,
    normal_scale: f32,
    occlusion_strength: f32,
    alpha_mode: u32,
    alpha_cutoff: f32,
    double_sided: u32,
    dielectric: f32,
    unlit: u32,
    clearcoat: f32,
    clearcoat_roughness: f32,
    specular: f32,
    clearcoat_normal_scale: f32,
    sheen_color: vec4<f32>,
    sheen_roughness: f32,
    anisotropy: f32,
    anisotropy_rotation: f32,
    transmission_texture: MaterialTexture,
    thickness_texture: MaterialTexture,
    attenuation_color: vec4<f32>,
    emissive_strength: f32,
    transmission: f32,
    ior: f32,
    thickness: f32,
    attenuation_distance: f32,
    iridescence: f32,
    iridescence_ior: f32,
    iridescence_thickness_minimum: f32,
    iridescence_thickness_maximum: f32,
    dispersion: f32,
    specular_color: vec4<f32>,
    specular_color_texture: MaterialTexture,
};

fn placed_uv(held: MaterialTexture, first: vec2<f32>, second: vec2<f32>) -> vec2<f32> {
    let uv = select(first, second, held.coordinate == TEXTURE_COORDINATE_SECOND);
    let scaled = uv * held.placement.zw;
    let turned = vec2<f32>(
        scaled.x * held.rotation.x - scaled.y * held.rotation.y,
        scaled.x * held.rotation.y + scaled.y * held.rotation.x,
    );
    return turned + held.placement.xy;
}

struct PointLight {
    position: vec4<f32>,
    radiance: vec4<f32>,
    shadow: vec4<f32>,
    spot: vec4<f32>,
    spot_right: vec4<f32>,
    spot_up: vec4<f32>,
};

struct Cascade {
    clip0: vec4<f32>,
    clip1: vec4<f32>,
    clip2: vec4<f32>,
    clip3: vec4<f32>,
    atlas: vec4<f32>,
    split: f32,
    texel: f32,
    depth_span: f32,
    atlas_texel: f32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
    pad3: u32,
};

struct Motion {
    previous0: vec4<f32>,
    previous1: vec4<f32>,
    previous2: vec4<f32>,
    previous3: vec4<f32>,
    clip0: vec4<f32>,
    clip1: vec4<f32>,
    clip2: vec4<f32>,
    clip3: vec4<f32>,
    eye: vec4<f32>,
    forward: vec4<f32>,
    vertical: f32,
    base: u32,
    previous: u32,
    pad0: u32,
};

struct Temporal {
    inverse0: vec4<f32>,
    inverse1: vec4<f32>,
    inverse2: vec4<f32>,
    inverse3: vec4<f32>,
    previous0: vec4<f32>,
    previous1: vec4<f32>,
    previous2: vec4<f32>,
    previous3: vec4<f32>,
    eye: vec4<f32>,
    forward: vec4<f32>,
    previous_eye: vec4<f32>,
    previous_forward: vec4<f32>,
    near: f32,
    far: f32,
    vertical: f32,
    width: f32,
    height: f32,
    tolerance: f32,
    minimum: f32,
    maximum: f32,
    motion: f32,
    variance: f32,
    search: u32,
    pad0: u32,
    pad1: u32,
};

struct Light {
    direction: vec4<f32>,
    radiance: vec4<f32>,
    irradiance0: vec4<f32>,
    irradiance1: vec4<f32>,
    irradiance2: vec4<f32>,
    irradiance3: vec4<f32>,
    irradiance4: vec4<f32>,
    irradiance5: vec4<f32>,
    irradiance6: vec4<f32>,
    irradiance7: vec4<f32>,
    irradiance8: vec4<f32>,
    environment0: vec4<f32>,
    environment1: vec4<f32>,
    environment2: vec4<f32>,
    rayleigh: vec4<f32>,
    mie: vec4<f32>,
    absorption: vec4<f32>,
    intensity: f32,
    levels: f32,
    vertical: f32,
    probes: u32,
    fog_color: vec4<f32>,
    fog_density: f32,
    fog_height: f32,
    fog_scale: f32,
    fog_volume: f32,
};

struct ProbeGrid {
    origin: vec4<f32>,
    dims: vec4<f32>,
};

struct Sky {
    inverse0: vec4<f32>,
    inverse1: vec4<f32>,
    inverse2: vec4<f32>,
    inverse3: vec4<f32>,
    eye: vec4<f32>,
    environment0: vec4<f32>,
    environment1: vec4<f32>,
    environment2: vec4<f32>,
    intensity: f32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
};

struct BakeLevel {
    roughness: f32,
    vertical: f32,
    pad0: u32,
    pad1: u32,
};

struct IrradianceSetup {
    width: u32,
    height: u32,
    texels: u32,
    partials: u32,
    window_begin: u32,
    window_end: u32,
};

struct Irradiance {
    coefficient0: vec4<f32>,
    coefficient1: vec4<f32>,
    coefficient2: vec4<f32>,
    coefficient3: vec4<f32>,
    coefficient4: vec4<f32>,
    coefficient5: vec4<f32>,
    coefficient6: vec4<f32>,
    coefficient7: vec4<f32>,
    coefficient8: vec4<f32>,
};

struct Atlas {
    face: f32,
    vertical: f32,
    texel: f32,
    focal: f32,
    near: f32,
    far: f32,
    pad0: f32,
    pad1: f32,
};

struct Atmosphere {
    rayleigh: vec4<f32>,
    mie: vec4<f32>,
    absorption: vec4<f32>,
    ozone: vec4<f32>,
    ground: vec4<f32>,
    sun: vec4<f32>,
    altitude: f32,
    anisotropy: f32,
    vertical: f32,
    width: f32,
    height: f32,
    disk: u32,
    pad0: u32,
    pad1: u32,
};

struct Bloom {
    source_width: f32,
    source_height: f32,
    vertical: f32,
    threshold: f32,
    knee: f32,
};

struct BloomUp {
    source_width: f32,
    source_height: f32,
    vertical: f32,
};

struct Tonemap {
    vertical: f32,
    intensity: f32,
    source_width: f32,
    source_height: f32,
};

struct TransparentSetup {
    width: u32,
    height: u32,
    ratio: f32,
    near: f32,
};

struct OitNode {
    depth: u32,
    color: u32,
    motion: u32,
    link: u32,
};
