struct VertexOut {
    @builtin(position) position: vec4<f32>,
};

@vertex
fn vertex(@builtin(vertex_index) vertex: u32) -> VertexOut {
    var x = -1.0;
    var y = -1.0;
    if vertex == 1u {
        x = 3.0;
    }
    if vertex == 2u {
        y = 3.0;
    }
    var out: VertexOut;
    out.position = vec4<f32>(x, y, 1.0, 1.0);
    return out;
}

@fragment
fn fragment() {}
