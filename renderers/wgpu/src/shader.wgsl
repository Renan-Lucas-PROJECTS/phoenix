// Phoenix wgpu base shader: premultiplied vertex color * texture.
// Coordinates arrive in logical canvas pixels (y down) and are mapped to NDC.

struct Globals {
    canvas: vec2<f32>,
    target_size: vec2<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(1) @binding(0) var texture_bind: texture_2d<f32>;
@group(1) @binding(1) var texture_sampler: sampler;

struct VertexIn {
    @location(0) pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
};

struct VertexOut {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) logical_pos: vec2<f32>,
};

@vertex
fn vs_main(in: VertexIn) -> VertexOut {
    var out: VertexOut;
    let ndc = vec2<f32>(
        in.pos.x / globals.canvas.x * 2.0 - 1.0,
        1.0 - in.pos.y / globals.canvas.y * 2.0,
    );
    out.clip_position = vec4<f32>(ndc, 0.0, 1.0);
    out.uv = in.uv;
    out.color = in.color;
    out.logical_pos = in.pos;
    return out;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    return in.color * textureSample(texture_bind, texture_sampler, in.uv);
}
