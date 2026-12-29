use std::thread::JoinHandle;

use dot_material::{wgsl_interpreter, wgsl_translation};
use wgpu::BufferUsages;

use crate::bind;
use crate::gpu::Gpu;
use crate::raster::{CARD, DOTS, GpuLoose, HIDDEN, MOTION, NO_SPLASH, SCENE};
use crate::rules::Rules;

/// Détails calculés ensemble pour un même point.
const PACK: u32 = 32;
const ENTRY_BYTES: u64 = 24;
/// Un point proche du seuil n'emploie que quelques détails de son paquet.
const SPARE: u32 = 4;
const MAX_WISHES: u32 = 1 << 14;

/// Tire des points de détail des règles de matière et les garde d'une image à l'autre.
///
/// L'interprète sait exécuter une règle dès son arrivée. Une traduction, plus rapide, est compilée
/// pendant ce temps dans un autre fil, puis prend sa place.
#[derive(Debug)]
pub(crate) struct Detail {
    pub claim: wgpu::ComputePipeline,
    pub admit: wgpu::ComputePipeline,
    pub evaluate: wgpu::ComputePipeline,
    pub expand: wgpu::ComputePipeline,
    pub store: Store,
    /// Détails affichés et calculés au plus par image.
    wanted: (u32, u32),
    layout: wgpu::PipelineLayout,
    /// Règles traduites dans `evaluate`.
    known: Vec<u32>,
    pending: Option<Translation>,
}

/// Mémoire des détails. Elle reste minuscule tant qu'aucune matière n'a de règle.
#[derive(Debug)]
pub(crate) struct Store {
    pub work: wgpu::Buffer,
    pub generated: wgpu::Buffer,
    pub cache: wgpu::Buffer,
    pub kept: wgpu::Buffer,
    pub room: DetailRoom,
    is_empty: bool,
}

impl Store {
    fn new(gpu: &Gpu, dots: u32, budget: u32) -> Self {
        let is_empty = dots == 0;
        let dots = dots.max(PACK * 16);
        let budget = budget.div_ceil(PACK).clamp(64, 1 << 14);
        let kept = (dots / PACK * SPARE).max(budget * 4).next_power_of_two();
        let room = DetailRoom {
            dots,
            packs: kept,
            wishes: MAX_WISHES,
            budget,
            kept: (kept - budget) / 10 * 9,
        };
        let buffer = |label, size: u64| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: BufferUsages::STORAGE,
                mapped_at_creation: false,
            })
        };
        Self {
            work: buffer("détails à faire", u64::from(room.packs + room.wishes + room.budget) * 8),
            generated: buffer("détails", u64::from(dots) * size_of::<GpuLoose>() as u64),
            cache: buffer("cache de détails", 16 + u64::from(kept) * 4 * ENTRY_BYTES),
            kept: buffer("détails gardés", u64::from(kept * PACK) * 16),
            room,
            is_empty,
        }
    }
}

/// Places disponibles pour les détails d'une image.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DetailRoom {
    pub dots: u32,
    pub packs: u32,
    pub wishes: u32,
    pub budget: u32,
    /// Paquets que le cache peut garder sans se renouveler sans cesse.
    pub kept: u32,
}

#[derive(Debug)]
struct Translation {
    rules: Vec<u32>,
    thread: Option<JoinHandle<Option<wgpu::ComputePipeline>>>,
}

impl Translation {
    fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    fn wait(&mut self) -> Option<wgpu::ComputePipeline> {
        self.thread.take()?.join().ok()?
    }
}

/// Un pilote graphique plante si le programme se termine pendant qu'il compile.
impl Drop for Translation {
    fn drop(&mut self) {
        self.wait();
    }
}

/// Shader qui trie les points, trace les plus petits avec `splash` et tire les détails des autres.
pub(crate) fn shader(gpu: &Gpu, splash: &str, translation: &str) -> wgpu::ShaderModule {
    bind::shader(
        &gpu.device,
        "détails",
        &[
            SCENE,
            MOTION,
            DOTS,
            include_str!("shaders/noise.wgsl"),
            include_str!("shaders/rule.wgsl"),
            &wgsl_interpreter(),
            translation,
            CARD,
            splash,
            HIDDEN,
            include_str!("shaders/classify.wgsl"),
            include_str!("shaders/detail.wgsl"),
        ],
    )
}

fn build(
    gpu: &Gpu,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    entry: &str,
) -> wgpu::ComputePipeline {
    gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(entry),
        layout: Some(layout),
        module,
        entry_point: Some(entry),
        compilation_options: Default::default(),
        cache: None,
    })
}

impl Detail {
    /// `dots` détails affichés au plus par image, `budget` calculés au plus par image.
    pub fn new(
        gpu: &Gpu,
        layout: wgpu::PipelineLayout,
        module: &wgpu::ShaderModule,
        dots: u32,
        budget: u32,
    ) -> Self {
        let build = |entry| build(gpu, &layout, module, entry);
        Self {
            claim: build("claim"),
            admit: build("admit"),
            evaluate: build("evaluate"),
            expand: build("expand"),
            store: Store::new(gpu, 0, 0),
            wanted: (dots, budget),
            layout,
            known: Vec::new(),
            pending: None,
        }
    }

    /// Lance ou récupère une traduction si les règles ont changé. Rend vrai si la mémoire des
    /// détails a été remplacée.
    pub fn refresh(&mut self, gpu: &Gpu, rules: &Rules) -> bool {
        let replaced = self.store.is_empty && rules.programs().next().is_some();
        if replaced {
            self.store = Store::new(gpu, self.wanted.0, self.wanted.1);
        }
        self.translate(gpu, rules);
        replaced
    }

    fn translate(&mut self, gpu: &Gpu, rules: &Rules) {
        if self.pending.as_ref().is_some_and(|pending| !pending.is_finished()) {
            return;
        }
        self.finish();
        let present: Vec<u32> = rules.programs().map(|(index, _)| index).collect();
        if present.iter().all(|index| self.known.contains(index)) {
            return;
        }
        let source = wgsl_translation(rules.programs());
        let (gpu, layout) = (gpu.clone(), self.layout.clone());
        let thread = std::thread::spawn(move || {
            let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
            let pipeline = build(&gpu, &layout, &shader(&gpu, NO_SPLASH, &source), "evaluate");
            let error = pollster::block_on(scope.pop());
            if let Some(error) = &error {
                log::warn!("règles interprétées, traduction refusée : {error}");
            }
            error.is_none().then_some(pipeline)
        });
        self.pending = Some(Translation { rules: present, thread: Some(thread) });
    }

    /// Attend la fin d'une traduction en cours.
    pub fn finish(&mut self) {
        let Some(mut pending) = self.pending.take() else { return };
        if let Some(pipeline) = pending.wait() {
            self.evaluate = pipeline;
        }
        // En cas d'échec, l'interprète continue sans nouvel essai pour ces règles.
        self.known = std::mem::take(&mut pending.rules);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use dot_core::rng::Rng;
    use dot_material::{Defaults, Instruction, Program, Site, library};
    use glam::{Vec3, Vec4};
    use wgpu::util::DeviceExt;

    use super::*;

    const SITES: usize = 512;
    const CHECK: &str = "
        struct Trial { p: vec4f, n: vec4f, base: vec4f, chance: vec4f, spot: vec4f, rule: vec4u }
        struct Answer { color: vec4f, shape: vec4f, light: vec4f }
        @group(3) @binding(0) var<storage, read> trials: array<Trial>;
        @group(3) @binding(1) var<storage, read_write> answers: array<Answer>;

        @compute @workgroup_size(64)
        fn check(@builtin(global_invocation_id) id: vec3u) {
            let trial = trials[id.x];
            var surface: Surface;
            surface.rule = trial.rule.x;
            surface.rule_size = trial.rule.y;
            surface.rule_index = trial.rule.z;
            surface.relief = 1000.0;
            let site = Site(trial.p.xyz, trial.n.xyz, trial.base.xyz, trial.chance.xyz, trial.spot.xyz);
            let painted = paint_rule(surface, site);
            let height = rule_height(surface, site);
            answers[id.x] = Answer(
                vec4f(painted.color, painted.last.x),
                vec4f(painted.shape, height),
                vec4f(painted.light, 0.0),
            );
        }";

    fn sites() -> Vec<Site> {
        let mut rng = Rng::new(9);
        let mut site = || Site {
            position: rng.direction() * 6.0,
            normal: rng.direction(),
            base: Vec3::new(rng.unit(), rng.unit(), rng.unit()),
            random: rng.unit(),
            curvature: rng.range(-1.0, 1.0),
            piece: rng.unit(),
            spot: rng.direction(),
        };
        (0..SITES).map(|_| site()).collect()
    }

    /// Évalue chaque règle à chaque endroit sur le GPU. Un numéro nul force l'interprète.
    fn run(gpu: &Gpu, programs: &[Program], translated: bool) -> Vec<[Vec4; 3]> {
        let mut code: Vec<Instruction> = Vec::new();
        let mut trials: Vec<[[f32; 4]; 6]> = Vec::new();
        for (index, program) in programs.iter().enumerate() {
            let (full, relief) = program.instructions();
            let number = if translated { index as u32 + 1 } else { 0 };
            let size = full.len() as u32 | (relief.len() as u32) << 16;
            let rule = [code.len() as u32, size, number, 0].map(f32::from_bits);
            code.extend(full);
            code.extend(relief);
            trials.extend(sites().iter().map(|site| {
                let wide = |v: Vec3| v.extend(0.0).to_array();
                let chance = [site.random, site.curvature, site.piece, 0.0];
                let (p, n) = (wide(site.position), wide(site.normal));
                [p, n, wide(site.base), chance, wide(site.spot), rule]
            }));
        }
        let translation = wgsl_translation((1..).zip(programs));
        let sources = [
            SCENE,
            MOTION,
            DOTS,
            include_str!("shaders/noise.wgsl"),
            include_str!("shaders/rule.wgsl"),
            &wgsl_interpreter(),
            &translation,
            CHECK,
        ];
        let device = &gpu.device;
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module: &bind::shader(device, "parité", &sources),
            entry_point: Some("check"),
            compilation_options: Default::default(),
            cache: None,
        });
        let upload = |contents: &[u8]| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents,
                usage: BufferUsages::STORAGE,
            })
        };
        let size = (trials.len() * 48) as u64;
        let buffer = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let (code, inputs) =
            (upload(bytemuck::cast_slice(&code)), upload(bytemuck::cast_slice(&trials)));
        let answers = buffer(BufferUsages::STORAGE | BufferUsages::COPY_SRC);
        let readback = buffer(BufferUsages::MAP_READ | BufferUsages::COPY_DST);
        let group = |index, entries: &[(u32, &wgpu::Buffer)]| {
            let entries: Vec<_> = entries
                .iter()
                .map(|(binding, buffer)| wgpu::BindGroupEntry {
                    binding: *binding,
                    resource: buffer.as_entire_binding(),
                })
                .collect();
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &pipeline.get_bind_group_layout(index),
                entries: &entries,
            })
        };
        let (world, own) = (group(0, &[(5, &code)]), group(3, &[(0, &inputs), (1, &answers)]));
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &world, &[]);
            pass.set_bind_group(3, &own, &[]);
            pass.dispatch_workgroups((trials.len() as u32).div_ceil(64), 1, 1);
        }
        encoder.copy_buffer_to_buffer(&answers, 0, &readback, 0, size);
        gpu.queue.submit([encoder.finish()]);
        readback.map_async(wgpu::MapMode::Read, .., |result| result.unwrap());
        gpu.wait();
        let bytes = readback.get_mapped_range(..).unwrap();
        bytemuck::pod_collect_to_vec::<u8, [Vec4; 3]>(&bytes)
    }

    #[test]
    fn une_regle_vaut_la_meme_chose_sur_le_gpu() {
        let Ok(gpu) = Gpu::headless() else { return };
        let defaults = Defaults { roughness: 0.4, metallic: 0.2, emission: 1.0, translucency: 0.3 };
        let every_operation = "
            let a = clamp(mod(p * 3, 1.7), 0.1, 1) + abs(floor(p)) * 0.1
            let b = normalize(p + vec(spot.x, curvature, piece)) * pow(saturate(p.x), 1.5)
            color = mix(a, b, smoothstep(-1, 1, dot(p, n))) / (1 + length(p)) + edges(p)
            height = sin(p.x) * cos(p.y) + sqrt(abs(p.z)) - ridges(p, 2) + max(p.x, min(p.y, 0))
            roughness = step(0.5, fract(p.x)) * cells(p) + 0.1 * patches(p)
            emission = noise(warp(p, 0.4), 4) * distance(p, n)";
        let sources = library::names().filter_map(library::source).chain([every_operation]);
        let programs: Vec<Program> =
            sources.map(|source| Program::compile(source, &defaults).unwrap()).collect();
        for translated in [false, true] {
            let answers = run(&gpu, &programs, translated);
            for (index, (program, answers)) in
                programs.iter().zip(answers.chunks(SITES)).enumerate()
            {
                let mut far = 0;
                for (site, [color, shape, light]) in sites().iter().zip(answers) {
                    let one = program.paint(site);
                    let expected = [
                        one.color.extend(one.translucency),
                        Vec4::new(one.height, one.size, one.density, program.height(site)),
                        Vec4::new(one.roughness, one.metallic, one.emission, 0.0),
                    ];
                    let close = expected
                        .iter()
                        .zip([color, shape, light])
                        .all(|(a, b)| (*a - *b).abs().cmple(a.abs() * 2.0e-3 + 2.0e-3).all());
                    far += usize::from(!close);
                }
                // Un arrondi différent peut faire basculer un point posé sur une limite nette.
                assert!(far * 100 <= SITES, "règle {index}, traduite {translated} : {far} écarts");
            }
        }
    }
}
