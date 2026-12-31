//! Stable's GLSL ES 1.00 (and the game's own shaders, written the same way) as the GLSL 4.50 that CafeGLSL compiles: it only takes
//! separable shaders, so attributes, varyings and samplers get explicit locations, `gl_FragColor` becomes output 0 and `texture2D` the
//! core `texture`. The vertex shader also flips y after the shader's own `main`, so render targets are stored bottom row first as in GL.

/// `src` as GLSL 4.50. `attribs`: the attribute slots the program binds by name (`bind_attrib_location`); `varyings`: the varying names in
/// slot order, filled by the vertex shader and matched by the fragment shader (which must be translated after it).
pub fn translate(
    src: &str,
    vertex: bool,
    attribs: &[(String, u32)],
    varyings: &mut Vec<String>,
) -> String {
    let (mut body, mut samplers) = (String::new(), 0);
    for line in src.lines() {
        if line.trim_start().starts_with('#') {
            body += line;
            body.push('\n');
            continue;
        }
        let parts: Vec<String> = line
            .split(';')
            .map(|stmt| {
                declaration(stmt, vertex, attribs, varyings, &mut samplers)
                    .unwrap_or_else(|| stmt.to_string())
            })
            .collect();
        body += &parts.join(";");
        body.push('\n');
    }
    let mut body = replace_word(&body, "texture2D", "texture");
    let mut head = String::from("#version 450\n");
    if vertex {
        body = replace_word(&body, "main", "osm_main");
        body += "\nvoid main() { osm_main(); gl_Position.y = -gl_Position.y; }\n";
    } else if body.contains("gl_FragColor") {
        body = replace_word(&body, "gl_FragColor", "osm_FragColor");
        head += "layout(location = 0) out vec4 osm_FragColor;\n";
    }
    head + &body
}

/// One `attribute` / `varying` / sampler declaration with its location, None for any other statement.
fn declaration(
    stmt: &str,
    vertex: bool,
    attribs: &[(String, u32)],
    varyings: &mut Vec<String>,
    samplers: &mut u32,
) -> Option<String> {
    let words: Vec<&str> = stmt.split_whitespace().collect();
    let name = || words.last().copied().unwrap_or_default().to_string();
    let indent = &stmt[..stmt.len() - stmt.trim_start().len()];
    match words.as_slice() {
        ["attribute", ty, _] if vertex => {
            let slot = attribs
                .iter()
                .find(|(n, _)| *n == name())
                .map_or(0, |a| a.1);
            Some(format!(
                "{indent}layout(location = {slot}) in {ty} {}",
                name()
            ))
        }
        ["varying", ty @ .., _] => {
            let slot = varyings
                .iter()
                .position(|v| *v == name())
                .unwrap_or_else(|| {
                    varyings.push(name());
                    varyings.len() - 1
                });
            Some(format!(
                "{indent}layout(location = {slot}) {} {} {}",
                if vertex { "out" } else { "in" },
                ty.join(" "),
                name()
            ))
        }
        ["uniform", "sampler2D", _] => {
            *samplers += 1;
            Some(format!(
                "{indent}layout(binding = {}) uniform sampler2D {}",
                *samplers - 1,
                name()
            ))
        }
        _ => None,
    }
}

/// `s` with each whole-word `from` (not part of a longer identifier) replaced by `to`.
fn replace_word(s: &str, from: &str, to: &str) -> String {
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find(from) {
        let (before, after) = (
            rest[..i].chars().next_back(),
            rest[i + from.len()..].chars().next(),
        );
        out += &rest[..i];
        out += if before.is_some_and(ident) || after.is_some_and(ident) {
            from
        } else {
            to
        };
        rest = &rest[i + from.len()..];
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    const VS: &str = "attribute vec2 m_Position;\nattribute vec4 m_Colour;\nvarying vec4 v_Colour;\nuniform mat4 g_ProjMatrix;\n\nvoid main(void)\n{\n\tgl_Position = g_ProjMatrix * vec4(m_Position, 1.0, 1.0);\n\tv_Colour = m_Colour;\n}";
    const FS: &str = "#ifdef GL_ES\n    precision mediump float;\n#endif\nvarying vec4 v_Colour;\nuniform sampler2D m_Sampler; uniform sampler2D other;\nvoid main(void)\n{\n\tgl_FragColor = v_Colour * texture2D(m_Sampler, vec2(0.5));\n}";

    #[test]
    fn locations_outputs_and_the_flip() {
        let attribs = [("m_Position".to_string(), 0), ("m_Colour".to_string(), 1)];
        let mut varyings = vec![];
        let vs = translate(VS, true, &attribs, &mut varyings);
        assert!(vs.starts_with("#version 450\n"));
        assert!(vs.contains("layout(location = 1) in vec4 m_Colour;"));
        assert!(vs.contains("layout(location = 0) out vec4 v_Colour;"));
        assert!(
            vs.contains("void osm_main(void)")
                && vs.contains("void main() { osm_main(); gl_Position.y = -gl_Position.y; }")
        );
        let fs = translate(FS, false, &attribs, &mut varyings);
        assert!(fs.contains("layout(location = 0) out vec4 osm_FragColor;"));
        assert!(fs.contains("layout(location = 0) in vec4 v_Colour;"));
        assert!(fs.contains("layout(binding = 0) uniform sampler2D m_Sampler; layout(binding = 1) uniform sampler2D other;"));
        assert!(fs.contains("osm_FragColor = v_Colour * texture(m_Sampler"));
        assert!(fs.contains("#ifdef GL_ES\n    precision mediump float;\n#endif"));
    }

    #[test]
    fn whole_words_only() {
        assert_eq!(
            replace_word(
                "texture2D(a) my_texture2D texture2Dx",
                "texture2D",
                "texture"
            ),
            "texture(a) my_texture2D texture2Dx"
        );
    }
}
