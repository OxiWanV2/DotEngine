use std::collections::HashMap;

use dot_core::noise::MAX_OCTAVES;
use glam::Vec3;

use crate::error::{Place, Result, RuleError};
use crate::program::{INPUTS, Instruction, MAX_INSTRUCTIONS, Op, Program, REGISTERS};
use crate::token::{Token, tokenize};

/// Longueur maximale d'une règle, en octets.
pub const MAX_SOURCE: usize = 16 * 1024;
/// Coût maximal d'une règle, à peu près le nombre d'opérations sur des vecteurs.
pub const MAX_COST: u32 = 500;
const MAX_NODES: usize = 4096;
const MAX_DEPTH: u32 = 48;
const MAX_STOPS: usize = 8;
const DEFAULT_OCTAVES: u8 = 1;

/// Propriétés de la matière quand sa règle ne les précise pas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Defaults {
    pub roughness: f32,
    pub metallic: f32,
    pub emission: f32,
    pub translucency: f32,
}

impl From<&dot_format::Material> for Defaults {
    fn from(material: &dot_format::Material) -> Self {
        Self {
            roughness: material.roughness,
            metallic: material.metallic,
            emission: material.emission,
            translucency: material.translucency,
        }
    }
}

const PROPERTIES: [&str; 8] =
    ["color", "height", "size", "density", "roughness", "metallic", "emission", "translucency"];
const SOURCES: [&str; 10] =
    ["p", "n", "base", "random", "curvature", "piece", "spot", "slope", "altitude", "pi"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Value {
    node: u16,
    vector: bool,
}

#[derive(Clone, Copy, Debug)]
struct Node {
    op: Op,
    args: [u16; 3],
    extra: u8,
    constant: Vec3,
}

type Key = (Op, [u16; 3], u8, [u32; 3]);

struct Compiler<'a> {
    tokens: Vec<(Token<'a>, Place)>,
    at: usize,
    depth: u32,
    nodes: Vec<Node>,
    known: HashMap<Key, u16>,
    names: Vec<(&'a str, Value)>,
    properties: [Value; PROPERTIES.len()],
}

impl Program {
    /// Compile une règle. Un texte invalide ou trop coûteux est refusé en entier.
    pub fn compile(source: &str, defaults: &Defaults) -> Result<Self> {
        let start = Place { line: 1, column: 1 };
        if source.len() > MAX_SOURCE {
            return Err(start.error(format!("règle de plus de {MAX_SOURCE} octets")));
        }
        let mut compiler = Compiler {
            tokens: tokenize(source)?,
            at: 0,
            depth: 0,
            nodes: Vec::new(),
            known: HashMap::new(),
            names: Vec::new(),
            properties: [Value { node: 2, vector: true }; PROPERTIES.len()],
        };
        // Les entrées occupent les premiers registres et n'ont pas d'instruction.
        for index in 0..INPUTS as u16 {
            let node = Node { op: Op::Output, args: [index; 3], extra: 0, constant: Vec3::ZERO };
            compiler.nodes.push(node);
        }
        let initial = [
            0.0,
            1.0,
            1.0,
            defaults.roughness,
            defaults.metallic,
            defaults.emission,
            defaults.translucency,
        ];
        for (index, value) in initial.into_iter().enumerate() {
            compiler.properties[index + 1] = compiler.number(value);
        }
        compiler.statements(false)?;
        compiler.finish().map_err(|message| start.error(message))
    }
}

/// Nombre d'arguments réellement lus par une opération.
fn arity(op: Op) -> usize {
    match op {
        Op::Constant => 0,
        Op::Join | Op::Mix | Op::Smoothstep => 3,
        Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Min | Op::Max | Op::Pow | Op::Step => 2,
        Op::Mod | Op::Dot => 2,
        _ => 1,
    }
}

impl<'a> Compiler<'a> {
    fn peek(&self) -> (Token<'a>, Place) {
        self.tokens[self.at.min(self.tokens.len() - 1)]
    }

    fn next(&mut self) -> (Token<'a>, Place) {
        let token = self.peek();
        self.at += 1;
        token
    }

    fn accept(&mut self, symbol: char) -> bool {
        let found = self.peek().0 == Token::Symbol(symbol);
        self.at += usize::from(found);
        found
    }

    fn expect(&mut self, symbol: char) -> Result<()> {
        if self.accept(symbol) {
            return Ok(());
        }
        let (found, place) = self.peek();
        Err(place.error(format!("« {symbol} » attendu avant {found}")))
    }

    fn push(&mut self, op: Op, args: [Value; 3], extra: u8, vector: bool) -> Value {
        let used = arity(op);
        let args: [u16; 3] = std::array::from_fn(|i| if i < used { args[i].node } else { 0 });
        let inputs = args.map(|index| self.nodes[usize::from(index)]);
        if inputs[..used].iter().all(|node| node.op == Op::Constant) {
            return self.constant(op.apply(inputs.map(|node| node.constant), extra), vector);
        }
        self.intern(Node { op, args, extra, constant: Vec3::ZERO }, vector)
    }

    fn intern(&mut self, node: Node, vector: bool) -> Value {
        let bits = node.constant.to_array().map(f32::to_bits);
        let next = self.nodes.len() as u16;
        let index = *self.known.entry((node.op, node.args, node.extra, bits)).or_insert(next);
        if index == next {
            self.nodes.push(node);
        }
        Value { node: index, vector }
    }

    fn constant(&mut self, constant: Vec3, vector: bool) -> Value {
        self.intern(Node { op: Op::Constant, args: [0; 3], extra: 0, constant }, vector)
    }

    fn number(&mut self, value: f32) -> Value {
        self.constant(Vec3::splat(value), false)
    }

    fn unary(&mut self, op: Op, value: Value) -> Value {
        self.push(op, [value; 3], 0, value.vector)
    }

    fn binary(&mut self, op: Op, a: Value, b: Value) -> Value {
        self.push(op, [a, b, b], 0, a.vector || b.vector)
    }

    fn blend(&mut self, a: Value, b: Value, share: Value) -> Value {
        if a.node == b.node {
            return a;
        }
        self.push(Op::Mix, [a, b, share], 0, a.vector || b.vector || share.vector)
    }

    fn pick(&mut self, value: Value, axis: u8) -> Value {
        if value.vector { self.push(Op::Pick, [value; 3], axis, false) } else { value }
    }

    fn saturate(&mut self, value: Value) -> Value {
        let (zero, one) = (self.number(0.0), self.number(1.0));
        let raised = self.binary(Op::Max, value, zero);
        self.binary(Op::Min, raised, one)
    }

    fn statements(&mut self, nested: bool) -> Result<()> {
        loop {
            let (token, place) = self.next();
            if self.nodes.len() > MAX_NODES {
                return Err(place.error("règle trop complexe"));
            }
            match token {
                Token::Symbol(';') => {}
                Token::Symbol('}') if nested => return Ok(()),
                Token::End if !nested => return Ok(()),
                Token::Name("let") => {
                    let (name, place) = self.next();
                    let Token::Name(name) = name else {
                        return Err(place.error(format!("nom attendu après « let », pas {name}")));
                    };
                    let reserved = PROPERTIES.contains(&name) || SOURCES.contains(&name);
                    if reserved || matches!(name, "let" | "layer") {
                        return Err(place.error(format!("« {name} » est un nom réservé")));
                    }
                    self.expect('=')?;
                    let value = self.expression()?;
                    self.names.push((name, value));
                }
                Token::Name("layer") => self.layer(place)?,
                Token::Name(name) => {
                    let Some(index) = PROPERTIES.iter().position(|known| *known == name) else {
                        return Err(place.error(format!(
                            "« {name} » n'est pas une propriété ({}). Pour une valeur \
                             intermédiaire, écrire « let {name} = ... »",
                            PROPERTIES.join(", ")
                        )));
                    };
                    self.expect('=')?;
                    let value = self.expression()?;
                    if value.vector && index != 0 {
                        return Err(place.error(format!("« {name} » attend un nombre")));
                    }
                    self.properties[index] = value;
                }
                other => return Err(place.error(format!("instruction attendue, pas {other}"))),
            }
        }
    }

    fn layer(&mut self, place: Place) -> Result<()> {
        self.enter(place)?;
        let mask = self.expression()?;
        if mask.vector {
            return Err(place.error("le masque d'une couche doit être un nombre"));
        }
        let mask = self.saturate(mask);
        self.expect('{')?;
        let (before, visible) = (self.properties, self.names.len());
        self.statements(true)?;
        self.names.truncate(visible);
        for (index, before) in before.into_iter().enumerate() {
            self.properties[index] = self.blend(before, self.properties[index], mask);
        }
        self.depth -= 1;
        Ok(())
    }

    fn enter(&mut self, place: Place) -> Result<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(place.error("trop de niveaux imbriqués"));
        }
        Ok(())
    }

    fn expression(&mut self) -> Result<Value> {
        self.enter(self.peek().1)?;
        let mut left = self.product()?;
        loop {
            let op = match self.peek().0 {
                Token::Symbol('+') => Op::Add,
                Token::Symbol('-') => Op::Sub,
                _ => break,
            };
            self.at += 1;
            let right = self.product()?;
            left = self.binary(op, left, right);
        }
        self.depth -= 1;
        Ok(left)
    }

    fn product(&mut self) -> Result<Value> {
        let mut left = self.factor()?;
        loop {
            let op = match self.peek().0 {
                Token::Symbol('*') => Op::Mul,
                Token::Symbol('/') => Op::Div,
                _ => return Ok(left),
            };
            self.at += 1;
            let right = self.factor()?;
            left = self.binary(op, left, right);
        }
    }

    fn factor(&mut self) -> Result<Value> {
        let mut negative = false;
        while self.accept('-') {
            negative = !negative;
        }
        let mut value = self.primary()?;
        while self.accept('.') {
            let (axis, place) = self.next();
            let axis = match axis {
                Token::Name("x" | "r") => 0,
                Token::Name("y" | "g") => 1,
                Token::Name("z" | "b") => 2,
                other => return Err(place.error(format!("x, y ou z attendu, pas {other}"))),
            };
            value = self.pick(value, axis);
        }
        if negative {
            let minus = self.number(-1.0);
            value = self.binary(Op::Mul, value, minus);
        }
        Ok(value)
    }

    fn primary(&mut self) -> Result<Value> {
        let (token, place) = self.next();
        match token {
            Token::Number(value) => Ok(self.number(value)),
            Token::Color(color) => Ok(self.constant(color, true)),
            Token::Symbol('(') => {
                let value = self.expression()?;
                self.expect(')')?;
                Ok(value)
            }
            Token::Name(name) if self.accept('(') => {
                let mut args = Vec::new();
                while !self.accept(')') {
                    if !args.is_empty() {
                        self.expect(',')?;
                    }
                    args.push(self.expression()?);
                    if args.len() > MAX_STOPS + 1 {
                        return Err(place.error(format!("trop d'arguments pour « {name} »")));
                    }
                }
                self.call(name, &args, place)
            }
            Token::Name(name) => self.lookup(name, place),
            other => Err(place.error(format!("valeur attendue, pas {other}"))),
        }
    }

    fn lookup(&mut self, name: &str, place: Place) -> Result<Value> {
        if let Some((_, value)) = self.names.iter().rev().find(|(known, _)| *known == name) {
            return Ok(*value);
        }
        if let Some(index) = PROPERTIES.iter().position(|known| *known == name) {
            return Ok(self.properties[index]);
        }
        let input = |node| Value { node, vector: true };
        Ok(match name {
            "p" => input(0),
            "n" => input(1),
            "base" => input(2),
            "random" => self.pick(input(3), 0),
            "curvature" => self.pick(input(3), 1),
            "piece" => self.pick(input(3), 2),
            "spot" => input(4),
            "altitude" => self.pick(input(0), 1),
            "slope" => {
                let (up, one) = (self.pick(input(1), 1), self.number(1.0));
                self.binary(Op::Sub, one, up)
            }
            "pi" => self.number(std::f32::consts::PI),
            _ => return Err(place.error(format!("« {name} » est inconnu"))),
        })
    }

    fn call(&mut self, name: &str, args: &[Value], place: Place) -> Result<Value> {
        let wrong = || place.error(format!("nombre d'arguments incorrect pour « {name} »"));
        let vector = args.iter().any(|value| value.vector);
        Ok(match (name, args) {
            ("abs", &[a]) => self.unary(Op::Abs, a),
            ("floor", &[a]) => self.unary(Op::Floor, a),
            ("fract", &[a]) => self.unary(Op::Fract, a),
            ("sqrt", &[a]) => self.unary(Op::Sqrt, a),
            ("sin", &[a]) => self.unary(Op::Sin, a),
            ("cos", &[a]) => self.unary(Op::Cos, a),
            ("normalize", &[a]) => self.unary(Op::Normalize, a),
            ("saturate", &[a]) => self.saturate(a),
            ("min", &[a, b]) => self.binary(Op::Min, a, b),
            ("max", &[a, b]) => self.binary(Op::Max, a, b),
            ("pow", &[a, b]) => self.binary(Op::Pow, a, b),
            ("step", &[a, b]) => self.binary(Op::Step, a, b),
            ("mod", &[a, b]) => self.binary(Op::Mod, a, b),
            ("clamp", &[a, low, high]) => {
                let raised = self.binary(Op::Max, a, low);
                self.binary(Op::Min, raised, high)
            }
            ("mix", &[a, b, t]) => self.push(Op::Mix, [a, b, t], 0, vector),
            ("smoothstep", &[a, b, x]) => self.push(Op::Smoothstep, [a, b, x], 0, vector),
            ("dot", &[a, b]) => self.push(Op::Dot, [a, b, b], 0, false),
            ("length", &[a]) => self.push(Op::Length, [a; 3], 0, false),
            ("distance", &[a, b]) => {
                let gap = self.binary(Op::Sub, a, b);
                self.push(Op::Length, [gap; 3], 0, false)
            }
            ("vec", &[_, _, _]) if vector => {
                return Err(place.error("« vec » attend trois nombres"));
            }
            ("vec", &[x, y, z]) => self.push(Op::Join, [x, y, z], 0, true),
            ("noise", &[a]) => self.push(Op::Noise, [a; 3], DEFAULT_OCTAVES, false),
            ("ridges", &[a]) => self.push(Op::Ridges, [a; 3], DEFAULT_OCTAVES, false),
            ("noise", &[a, octaves]) => {
                let octaves = self.octaves(octaves, place)?;
                self.push(Op::Noise, [a; 3], octaves, false)
            }
            ("ridges", &[a, octaves]) => {
                let octaves = self.octaves(octaves, place)?;
                self.push(Op::Ridges, [a; 3], octaves, false)
            }
            ("cells" | "edges" | "patches", &[a]) => {
                let cells = self.push(Op::Cells, [a; 3], 0, true);
                self.pick(
                    cells,
                    ["cells", "edges", "patches"].iter().position(|f| *f == name).unwrap_or(0)
                        as u8,
                )
            }
            ("warp", &[a, amount]) => {
                let push = self.push(Op::Turbulence, [a; 3], 0, true);
                let push = self.binary(Op::Mul, push, amount);
                self.binary(Op::Add, a, push)
            }
            ("ramp", [t, stops @ ..]) if stops.len() >= 2 => {
                let steps = (stops.len() - 1) as f32;
                let (steps, zero, one) = (self.number(steps), self.number(0.0), self.number(1.0));
                let along = self.binary(Op::Mul, *t, steps);
                let mut color = stops[0];
                for (index, stop) in stops[1..].iter().enumerate() {
                    let index = self.number(index as f32);
                    let share = self.binary(Op::Sub, along, index);
                    let share = self.binary(Op::Max, share, zero);
                    let share = self.binary(Op::Min, share, one);
                    color = self.blend(color, *stop, share);
                }
                color
            }
            (
                "abs" | "floor" | "fract" | "sqrt" | "sin" | "cos" | "normalize" | "saturate"
                | "min" | "max" | "pow" | "step" | "mod" | "clamp" | "mix" | "smoothstep" | "dot"
                | "length" | "distance" | "vec" | "noise" | "ridges" | "cells" | "edges"
                | "patches" | "warp" | "ramp",
                _,
            ) => return Err(wrong()),
            _ => return Err(place.error(format!("la fonction « {name} » n'existe pas"))),
        })
    }

    fn octaves(&self, value: Value, place: Place) -> Result<u8> {
        let node = self.nodes[usize::from(value.node)];
        let count = node.constant.x;
        let valid = node.op == Op::Constant && count.fract() == 0.0;
        if !valid || !(1.0..=MAX_OCTAVES as f32).contains(&count) {
            let message = format!("le nombre d'octaves est un entier fixe de 1 à {MAX_OCTAVES}");
            return Err(place.error(message));
        }
        Ok(count as u8)
    }

    fn finish(mut self) -> Result<Program, String> {
        let [color, height, size, density, roughness, metallic, emission, translucency] =
            self.properties;
        let flat = self.nodes[usize::from(height.node)];
        let moves = flat.op != Op::Constant || flat.constant != Vec3::ZERO;
        let whole = self.nodes[usize::from(density.node)];
        let pierces = whole.op != Op::Constant || whole.constant.x < 1.0;
        let shape = self.push(Op::Join, [height, size, density], 0, true);
        let light = self.push(Op::Join, [roughness, metallic, emission], 0, true);
        let outputs = [color, shape, light, translucency].map(|value| value.node);
        let (full, cost) = self.emit(&outputs)?;
        let (relief, _) = self.emit(&[self.zero(), height.node])?;
        if cost > MAX_COST {
            return Err(format!("règle trop coûteuse : {cost} pour un maximum de {MAX_COST}"));
        }
        Ok(Program { full, relief, moves, pierces, cost })
    }

    /// Nœud quelconque pour une sortie dont la valeur ne sert pas.
    fn zero(&self) -> u16 {
        2
    }

    /// Ordonne les nœuds utiles et leur attribue des registres, réutilisés dès que possible.
    fn emit(&self, outputs: &[u16]) -> Result<(Vec<Instruction>, u32), String> {
        let mut last_use = vec![None; self.nodes.len()];
        for output in outputs {
            last_use[usize::from(*output)] = Some(usize::MAX);
        }
        for index in (INPUTS..self.nodes.len()).rev() {
            if last_use[index].is_some() {
                let node = &self.nodes[index];
                for argument in &node.args[..arity(node.op)] {
                    last_use[usize::from(*argument)].get_or_insert(index);
                }
            }
        }

        let mut free: Vec<u8> = (INPUTS as u8..REGISTERS as u8).rev().collect();
        let mut place: Vec<u8> = (0..self.nodes.len()).map(|i| i.min(INPUTS) as u8).collect();
        let mut code = Vec::new();
        let mut cost = 0;
        for index in INPUTS..self.nodes.len() {
            if last_use[index].is_none() {
                continue;
            }
            let node = &self.nodes[index];
            let used = &node.args[..arity(node.op)];
            let args = node.args.map(|argument| place[usize::from(argument)]);
            for (position, argument) in used.iter().enumerate() {
                let argument = usize::from(*argument);
                let repeated = used[..position].contains(&(argument as u16));
                if argument >= INPUTS && last_use[argument] == Some(index) && !repeated {
                    free.push(place[argument]);
                }
            }
            let target = free.pop().ok_or("règle trop complexe : trop de valeurs simultanées")?;
            place[index] = target;
            cost += node.op.cost(node.extra);
            code.push(match node.op {
                Op::Constant => Instruction::constant(target, node.constant),
                op => Instruction::new(op, target, args, node.extra),
            });
        }
        for (slot, output) in outputs.iter().enumerate() {
            let from = place[usize::from(*output)];
            code.push(Instruction::new(Op::Output, slot as u8, [from; 3], 0));
        }
        if code.len() > MAX_INSTRUCTIONS {
            return Err(format!("règle trop longue : {} instructions", code.len()));
        }
        Ok((code, cost))
    }
}

impl From<RuleError> for String {
    fn from(error: RuleError) -> Self {
        error.to_string()
    }
}
