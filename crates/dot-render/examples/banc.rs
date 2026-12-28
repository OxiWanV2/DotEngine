//! Banc de test : mesure le temps GPU et le temps par image pour des scènes de plus en plus
//! chargées. `cargo run --release -p dot-render --example banc [largeur] [hauteur]`

use std::time::Instant;

use dot_core::rng::Rng;
use dot_core::{Primitive, Transform, build_tree};
use dot_format::Model;
use dot_render::{Camera, Canvas, Gpu, Instance, Renderer, Scene, Settings};
use glam::{DVec3, Quat, Vec2};

const WARMUP: u32 = 30;
const FRAMES: u32 = 200;

fn model(primitive: Primitive, spacing: f32, color: [u8; 4]) -> Model {
    let mut model = Model::from_dots(primitive.sample(spacing, color, 1));
    build_tree(&mut model);
    model
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args().skip(1).filter_map(|value| value.parse().ok());
    let size = (arguments.next().unwrap_or(1920), arguments.next().unwrap_or(1080));

    let gpu = Gpu::headless()?;
    let mut renderer = Renderer::new(&gpu, Canvas::FORMAT, Settings::default());
    let ground = Primitive::Plane { size: Vec2::splat(200.0) };
    let ground = renderer.add_model(&model(ground, 0.2, [110, 130, 90, 255]))?;
    let shapes = [
        model(Primitive::Sphere { radius: 1.0 }, 0.003, [200, 90, 70, 255]),
        model(Primitive::Torus { radius: 0.8, tube: 0.35 }, 0.003, [80, 130, 210, 255]),
        model(Primitive::Capsule { radius: 0.5, height: 1.0 }, 0.003, [210, 190, 90, 255]),
    ];
    let shapes =
        shapes.iter().map(|shape| renderer.add_model(shape)).collect::<Result<Vec<_>, _>>()?;

    let canvas = Canvas::new(&gpu, size.0, size.1);
    println!("{}, {} x {}", gpu.name(), size.0, size.1);
    println!(
        "{:>10} {:>16} {:>14} {:>10} {:>10} {:>12}",
        "objets", "points en scène", "retenus", "GPU (ms)", "total (ms)", "images/s"
    );
    for count in [100, 1_000, 10_000, 50_000] {
        let mut rng = Rng::new(count);
        let mut scene = Scene {
            instances: vec![Instance::new(ground, Transform::IDENTITY)],
            ..Default::default()
        };
        let mut total = 0u64;
        for index in 0..count as usize {
            let spread = 6.0 + (count as f32).sqrt() * 1.2;
            let place = DVec3::new(
                rng.range(-spread, spread).into(),
                rng.range(1.0, 1.4).into(),
                rng.range(-spread, spread).into(),
            );
            let turn = Quat::from_rotation_arc(glam::Vec3::Y, rng.direction());
            let shape = shapes[index % shapes.len()];
            scene.instances.push(Instance::new(shape, Transform::at(place).rotated(turn)));
            total += u64::from(renderer.model_dots(shape));
        }

        let frame = |index: u32, scene: &mut Scene, renderer: &mut Renderer| {
            let angle = f64::from(index) * 0.004;
            let eye = DVec3::new(angle.sin() * 9.0, 3.5, angle.cos() * 9.0);
            scene.camera = Camera::looking_at(eye, DVec3::new(0.0, 1.0, 0.0));
            renderer.render(scene, &canvas.view, size);
            gpu.wait();
        };
        renderer.cut();
        (0..WARMUP).for_each(|index| frame(index, &mut scene, &mut renderer));
        let mut busy = 0.0;
        let start = Instant::now();
        for index in 0..FRAMES {
            frame(WARMUP + index, &mut scene, &mut renderer);
            busy += renderer.stats().gpu_time();
        }
        let elapsed = start.elapsed().as_secs_f32() * 1000.0 / FRAMES as f32;
        println!(
            "{:>10} {:>16} {:>14} {:>10.2} {:>10.2} {:>12.0}",
            count,
            total,
            renderer.stats().selected,
            busy / FRAMES as f32,
            elapsed,
            1000.0 / elapsed
        );
        for (name, time) in &renderer.stats().passes {
            println!("{:>42} {name:<14} {time:>6.3} ms", "");
        }
    }
    Ok(())
}
