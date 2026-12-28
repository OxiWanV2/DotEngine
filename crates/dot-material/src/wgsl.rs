use std::fmt::Write;

use crate::program::{Decoded, INPUTS, Instruction, OUTPUTS, Op, Program};
use crate::{MAX_INSTRUCTIONS, REGISTERS};

/// Champs de la structure `Site` puis de la structure `Painted` des shaders, dans l'ordre des
/// registres d'entrée et des sorties.
const SITE: [&str; INPUTS] = ["position", "normal", "base", "chance", "spot"];
const PAINTED: [&str; OUTPUTS] = ["color", "shape", "light", "last"];

fn write_op(op: Op, args: [&str; 3], extra: &str) -> String {
    let [a, b, c] = args;
    let parts = [("$a", a), ("$b", b), ("$c", c), ("$x", extra)];
    let text = Op::ALL[op as usize].1.to_owned();
    parts.iter().fold(text, |text, (mark, value)| text.replace(mark, value))
}

/// Interprète capable d'exécuter n'importe quelle règle depuis le tampon `code`. Le shader doit
/// déclarer ce tampon, les structures et les fonctions de bruit.
pub fn wgsl_interpreter() -> String {
    let cases: String = Op::ALL
        .iter()
        .filter(|(op, _)| !matches!(op, Op::Constant | Op::Output))
        .map(|(op, _)| {
            let value = write_op(*op, ["a", "b", "c"], "extra");
            format!("            case {}u: {{ v = {value}; }}\n", *op as u8)
        })
        .collect();
    let inputs: String = SITE
        .iter()
        .enumerate()
        .map(|(index, field)| format!("    registers[{index}] = site.{field};\n"))
        .collect();
    format!(
        "fn interpret(site: Site, first: u32, count: u32) -> Painted {{
    var registers: array<vec3f, {REGISTERS}>;
    var painted: array<vec3f, {OUTPUTS}>;
{inputs}    for (var i = 0u; i < min(count, {MAX_INSTRUCTIONS}u); i++) {{
        let word = code[first + i];
        let op = word.x & 255u;
        let slot = word.x >> 8u & 31u;
        let a = registers[word.x >> 16u & 31u];
        if op == {output}u {{
            painted[slot & 3u] = a;
            continue;
        }}
        if op == {constant}u {{
            registers[slot] = bitcast<vec3f>(word.yzw);
            continue;
        }}
        let b = registers[word.x >> 24u & 31u];
        let c = registers[word.y & 31u];
        let extra = word.y >> 8u & 255u;
        var v = a;
        switch op {{
{cases}            default: {{}}
        }}
        registers[slot] = v;
    }}
    return Painted(painted[0], painted[1], painted[2], painted[3]);
}}
",
        output = Op::Output as u8,
        constant = Op::Constant as u8,
    )
}

/// Traduction directe de règles, bien plus rapide que l'interprète. Seules des instructions déjà
/// validées sont traduites : le texte d'une règle n'atteint jamais le compilateur du pilote.
///
/// Les deux fonctions produites, `paint_known` et `height_known`, rendent faux pour une règle
/// absente de la liste.
pub fn wgsl_translation<'a>(rules: impl Iterator<Item = (u32, &'a Program)>) -> String {
    let (mut bodies, mut paints, mut heights) = (String::new(), String::new(), String::new());
    for (index, program) in rules {
        translate(&mut bodies, &format!("paint_{index}"), &program.full);
        translate(&mut bodies, &format!("height_{index}"), &program.relief);
        for (cases, name) in [(&mut paints, "paint"), (&mut heights, "height")] {
            let _ = writeln!(
                cases,
                "        case {index}u: {{ *painted = {name}_{index}(site); return true; }}"
            );
        }
    }
    for (name, cases) in [("paint", paints), ("height", heights)] {
        let _ = write!(
            bodies,
            "fn {name}_known(rule: u32, site: Site, painted: ptr<function, Painted>) -> bool {{
    switch rule {{
{cases}        default: {{ return false; }}
    }}
}}
"
        );
    }
    bodies
}

fn translate(text: &mut String, name: &str, code: &[Instruction]) {
    let _ = writeln!(text, "fn {name}(site: Site) -> Painted {{\n    var painted: Painted;");
    for (index, field) in SITE.iter().enumerate() {
        let _ = writeln!(text, "    let r{index} = site.{field};");
    }
    let mut declared = [false; REGISTERS];
    for Decoded { op, target, args, extra, constant } in code.iter().map(Instruction::decode) {
        let args = args.map(|index| format!("r{index}"));
        let value = match op {
            Op::Constant => {
                let [x, y, z] = constant.to_array().map(f32::to_bits);
                format!("bitcast<vec3f>(vec3u({x:#x}u, {y:#x}u, {z:#x}u))")
            }
            _ => write_op(op, [&args[0], &args[1], &args[2]], &format!("{extra}u")),
        };
        if op == Op::Output {
            let _ = writeln!(text, "    painted.{} = {value};", PAINTED[target % OUTPUTS]);
            continue;
        }
        let known = std::mem::replace(&mut declared[target], true);
        let _ = writeln!(text, "    {}r{target} = {value};", if known { "" } else { "var " });
    }
    text.push_str("    return painted;\n}\n");
}
