use dot_format::{
    Channel, Clip, CustomShape, Dot, FIRST_CUSTOM_SHAPE, Facing, Grid, Group, Interpolation, Key,
    LOD_STEPS, Material, Model, Motion, Node, SHAPE_RESOLUTION, Shape, Track, Tree,
};

pub fn full_model() -> Model {
    let mut model = Model::new();
    model.meta.insert("nom".into(), "Lanterne".into());
    model.meta.insert("auteur".into(), "Équipe DotEngine".into());
    model.groups.push(Group {
        parent: Some(0),
        pivot: [0.0, 1.5, 0.0],
        rotation: [0.0, 0.0, 0.707_106_77, 0.707_106_77],
        scale: 1.25,
        visible: false,
        ..Group::new("anse")
    });
    model.materials.push(Material {
        roughness: 0.2,
        emission: 12.0,
        translucency: 0.4,
        facing: Facing::Camera,
        motion: Motion::Sway,
        motion_strength: 0.3,
        lit: false,
        solid: false,
        rule: Some("couleur = #ffcc66".into()),
        ..Material::new("flamme")
    });
    model.materials.push(Material { facing: Facing::Upright, ..Material::new("herbe") });
    model.shapes.push(CustomShape {
        name: "Serif".into(),
        field: (0..SHAPE_RESOLUTION * SHAPE_RESOLUTION).map(|i| (i % 251) as u8).collect(),
    });
    model.clips.push(Clip {
        name: "balancement".into(),
        duration: 2.0,
        looping: true,
        tracks: vec![Track {
            group: 1,
            channel: Channel::Rotation,
            interpolation: Interpolation::Smooth,
            keys: vec![
                Key { time: 0.0, value: [0.0, 0.0, 0.0, 1.0] },
                Key { time: 1.0, value: [0.0, 0.0, 1.0, 0.0] },
            ],
        }],
    });
    model.grid = Some(Grid { origin: [0.0; 3], cell: 0.0625 });

    let dots = [(0u16, 5u32), (0, 3), (1, 4)];
    let mut nodes = Vec::new();
    for (index, (group, count)) in dots.into_iter().enumerate() {
        let first = model.dots.len() as u32;
        for i in 0..count {
            let position = [i as f32 * 0.1, index as f32, -0.5];
            let shape = if i == 0 { FIRST_CUSTOM_SHAPE } else { Shape::Star.id() };
            let mut dot = Dot::new(position, 0.1, [10, 200, i as u8, 255])
                .with_normal([0.0, i as f32, 1.0])
                .with_material((i % 2) as u8)
                .with_group(group);
            dot.shape = shape;
            model.dots.push(dot);
        }
        let mut lod = [count; LOD_STEPS];
        lod[0] = 1;
        nodes.push(Node {
            min: [0.0, 0.0, -1.0],
            size: 4.0,
            first,
            count,
            first_child: 0,
            child_count: 0,
            level: 0,
            group,
            spacing: 4.0,
            lod_step: 0.25,
            finest: 0.1,
            lod,
        });
    }
    // Deux racines (nœuds 0 et 1) puis l'unique enfant de la première.
    nodes[1].group = 1;
    nodes[0].first_child = 2;
    nodes[0].child_count = 1;
    nodes[2].level = 1;
    model.tree = Some(Tree { roots: 2, nodes });
    model
}
