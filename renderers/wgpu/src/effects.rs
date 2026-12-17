//! GLSL effect bodies → WGSL translation through naga.
//!
//! Phoenix effects are written as the body of
//! `vec4 effect(vec2 uv, vec2 pos, vec4 color, vec4 tex)` with 16 float
//! parameters named `u_p[0..16]`. The GPU needs a complete fragment shader, so
//! this module wraps the body with the Phoenix bindings (globals, texture,
//! sampler and params), rewrites scalar `u_p[i]` accesses into a layout-valid
//! uniform array of `vec4`s, and lets naga's GLSL frontend emit WGSL.

fn is_ident(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Rewrites `u_p[expr]` into `phoenix_params.p[expr].x` (one scalar per
/// `vec4` so the block has a valid WGSL uniform layout).
fn rewrite_params(body: &str) -> Result<String, String> {
    let bytes = body.as_bytes();
    let mut out = String::with_capacity(body.len() + 64);
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            let start = i;
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            out.push_str(&body[start..i]);
            continue;
        }
        if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            let start = i;
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            out.push_str(&body[start..i]);
            continue;
        }
        if bytes[i] == b'u'
            && body[i..].starts_with("u_p")
            && (i == 0 || !is_ident(bytes[i - 1]))
            && (i + 3 >= bytes.len() || !is_ident(bytes[i + 3]))
        {
            let mut j = i + 3;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'[' {
                let mut depth = 0usize;
                let mut close = None;
                let mut k = j;
                while k < bytes.len() {
                    match bytes[k] {
                        b'[' => depth += 1,
                        b']' => {
                            depth -= 1;
                            if depth == 0 {
                                close = Some(k);
                                break;
                            }
                        }
                        _ => {}
                    }
                    k += 1;
                }
                let Some(close) = close else {
                    return Err("effect GLSL has an unterminated `u_p[` index".to_owned());
                };
                let inner = rewrite_params(body[j + 1..close].trim())?;
                out.push_str("phoenix_params.p[");
                out.push_str(&inner);
                out.push_str("].x");
                i = close + 1;
                continue;
            }
        }
        let ch = body[i..]
            .chars()
            .next()
            .expect("index is on a char boundary");
        out.push(ch);
        i += ch.len_utf8();
    }
    Ok(out)
}

fn effect_source(body: &str) -> String {
    format!(
        r#"#version 450
layout(set = 0, binding = 0) uniform Globals {{
    vec2 canvas;
    vec2 target;
}} phoenix_globals;
layout(set = 1, binding = 0) uniform texture2D phoenix_texture;
layout(set = 1, binding = 1) uniform sampler phoenix_sampler;
layout(set = 2, binding = 0) uniform PhoenixParams {{
    vec4 p[16];
}} phoenix_params;
layout(location = 0) in vec2 v_uv;
layout(location = 1) in vec4 v_color;
layout(location = 2) in vec2 v_pos;
layout(location = 0) out vec4 o_color;
{body}
void main() {{
    vec4 tex = texture(sampler2D(phoenix_texture, phoenix_sampler), v_uv);
    o_color = effect(v_uv, v_pos, v_color, tex);
}}
"#
    )
}

/// Compiles an effect GLSL body into a complete WGSL fragment shader module.
pub(crate) fn compile_glsl(body: &str, name: &str) -> Result<String, String> {
    let rewritten =
        rewrite_params(body).map_err(|error| format!("wgpu effect {name:?}: {error}"))?;
    let source = effect_source(&rewritten);
    let mut frontend = naga::front::glsl::Frontend::default();
    let module = frontend
        .parse(
            &naga::front::glsl::Options::from(naga::ShaderStage::Fragment),
            &source,
        )
        .map_err(|error| {
            format!(
                "wgpu effect {name:?}: GLSL parse failed:\n{}",
                error.emit_to_string(&source)
            )
        })?;
    let info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .map_err(|error| format!("wgpu effect {name:?}: GLSL validation failed: {error:?}"))?;
    naga::back::wgsl::write_string(&module, &info, naga::back::wgsl::WriterFlags::empty())
        .map_err(|error| format!("wgpu effect {name:?}: WGSL generation failed: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_scalar_param_indexes() {
        let body = "vec4 effect(vec2 uv, vec2 pos, vec4 color, vec4 tex) {
    float a = u_p[0] + u_p [ 3 ] + u_p[i + 1];
    float b = my_u_p[0];
    // u_p[9] in a comment stays untouched
    return vec4(a, b, 0.0, 1.0);
}";
        let out = rewrite_params(body).expect("rewrite");
        assert!(out.contains("phoenix_params.p[0].x"));
        assert!(out.contains("phoenix_params.p[3].x"));
        assert!(out.contains("phoenix_params.p[i + 1].x"));
        assert!(out.contains("my_u_p[0]"));
        assert!(out.contains("// u_p[9] in a comment stays untouched"));
        assert_eq!(
            rewrite_params("u_p[0"),
            Err("effect GLSL has an unterminated `u_p[` index".to_owned())
        );
    }

    #[test]
    fn compiles_real_effect_bodies_to_wgsl() {
        let body = r#"
void over(vec3 rgb, float a, inout vec3 acc, inout float acc_a) {
    acc = rgb * a + acc * (1.0 - a);
    acc_a = a + acc_a * (1.0 - a);
}
vec4 effect(vec2 uv, vec2 pos, vec4 color, vec4 tex) {
    float a = (1.0 - smoothstep(u_p[3], u_p[4], pow(uv.x, u_p[6]))) * u_p[5];
    vec3 acc = vec3(0.0);
    float acc_a = 0.0;
    if (a > 0.2) over(vec3(u_p[0], u_p[1], u_p[2]), a, acc, acc_a);
    return vec4(acc, acc_a);
}
"#;
        let wgsl = compile_glsl(body, "test").expect("compile");
        assert!(wgsl.contains("@fragment"));
        assert!(wgsl.contains("phoenix_params"));
        assert!(wgsl.contains("fn effect"));
        // The generated WGSL must itself be valid for naga/wgpu.
        let module = naga::front::wgsl::parse_str(&wgsl).expect("parse generated WGSL");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("validate generated WGSL");
    }

    #[test]
    fn reports_the_effect_name_on_errors() {
        let error = compile_glsl(
            "vec4 effect(vec2 uv, vec2 pos, vec4 color, vec4 tex) { return nope; }",
            "broken",
        )
        .expect_err("invalid GLSL must fail");
        assert!(error.contains("broken"), "unexpected: {error}");
        assert!(error.contains("GLSL"), "unexpected: {error}");
    }
}
