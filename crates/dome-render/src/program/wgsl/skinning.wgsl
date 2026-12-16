@group(0) @binding(SKIN_WORLDS) var<storage, read> skin_worlds: array<Joint>;
@group(0) @binding(SKIN_BINDS) var<storage, read> skin_binds: array<Joint>;
@group(0) @binding(SKIN_PALETTES) var<storage, read_write> skin_palettes: array<Joint>;

fn product(left: Joint, right: Joint) -> Joint {
    return Joint(
        column(left.col0, left.col1, left.col2, left.col3, right.col0),
        column(left.col0, left.col1, left.col2, left.col3, right.col1),
        column(left.col0, left.col1, left.col2, left.col3, right.col2),
        column(left.col0, left.col1, left.col2, left.col3, right.col3),
    );
}

@compute @workgroup_size(WORKGROUP)
fn compute(@builtin(global_invocation_id) id: vec3<u32>) {
    let at = id.x;
    skin_palettes[at] = product(skin_worlds[at], skin_binds[at]);
}
