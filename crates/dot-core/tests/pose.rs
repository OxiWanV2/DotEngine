#![allow(clippy::unwrap_used)]

use std::f32::consts::FRAC_PI_2;

use dot_core::Transform;
use dot_core::pose::{pose_matrices, rest_joints, sample_clip};
use dot_format::{Channel, Clip, Group, Interpolation, Key, Track};
use glam::{DVec3, Quat, Vec3};

#[test]
fn un_enfant_suit_la_rotation_de_son_parent_autour_du_pivot() {
    let mut groups = vec![Group::new("bras"), Group::new("main")];
    groups[0].pivot = [0.0, 1.0, 0.0];
    groups[0].rotation = Quat::from_rotation_z(FRAC_PI_2).to_array();
    groups[1].parent = Some(0);
    groups[1].pivot = [1.0, 1.0, 0.0];
    groups[1].translation = [0.5, 0.0, 0.0];
    groups[1].scale = 2.0;

    let matrices = pose_matrices(&groups, &rest_joints(&groups));
    let shoulder = matrices[0].transform_point3(Vec3::new(0.0, 1.0, 0.0));
    let wrist = matrices[1].transform_point3(Vec3::new(1.0, 1.0, 0.0));
    let finger = matrices[1].transform_point3(Vec3::new(1.1, 1.0, 0.0));
    assert!(shoulder.distance(Vec3::new(0.0, 1.0, 0.0)) < 1.0e-5);
    assert!(wrist.distance(Vec3::new(0.0, 2.5, 0.0)) < 1.0e-5, "{wrist}");
    assert!(finger.distance(Vec3::new(0.0, 2.7, 0.0)) < 1.0e-5, "{finger}");
}

#[test]
fn une_animation_bouclee_revient_a_son_debut() {
    let key = |time, value| Key { time, value };
    let track = |channel, interpolation, keys| Track { group: 0, channel, interpolation, keys };
    let turn = Quat::from_rotation_y(FRAC_PI_2).to_array();
    let clip = Clip {
        name: "marche".into(),
        duration: 2.0,
        looping: true,
        tracks: vec![
            track(
                Channel::Translation,
                Interpolation::Linear,
                vec![key(0.0, [0.0; 4]), key(2.0, [4.0, 0.0, 0.0, 0.0])],
            ),
            track(
                Channel::Rotation,
                Interpolation::Smooth,
                vec![key(0.0, Quat::IDENTITY.to_array()), key(2.0, turn)],
            ),
            track(
                Channel::Scale,
                Interpolation::Step,
                vec![key(0.0, [1.0, 0.0, 0.0, 0.0]), key(1.5, [3.0, 0.0, 0.0, 0.0])],
            ),
        ],
    };
    let at = |time| {
        let mut joints = rest_joints(&[Group::new("corps")]);
        sample_clip(&clip, time, &mut joints);
        joints[0]
    };
    assert_eq!(at(0.5).translation.x, 1.0);
    assert_eq!(at(2.5).translation.x, 1.0);
    assert_eq!((at(1.4).scale, at(1.6).scale), (1.0, 3.0));
    let half = at(1.0).rotation.to_scaled_axis();
    assert!(half.distance(Vec3::Y * FRAC_PI_2 * 0.5) < 1.0e-5);
}

#[test]
fn les_transformations_se_composent_et_s_inversent() {
    let parent = Transform::at(DVec3::new(1.0e7, 2.0, 3.0))
        .rotated(Quat::from_rotation_y(FRAC_PI_2))
        .scaled(2.0);
    let child = Transform::at(DVec3::new(1.0, 0.0, 0.0)).scaled(0.5);
    let both = parent.then(&child);
    let point = DVec3::new(0.25, -1.0, 4.0);
    assert!(both.apply(point).distance(parent.apply(child.apply(point))) < 1.0e-6);
    assert!(both.inverse_apply(both.apply(point)).distance(point) < 1.0e-6);
    let near = both.relative_to(parent.position).transform_point3(point.as_vec3());
    assert!(near.as_dvec3().distance(both.apply(point) - parent.position) < 1.0e-5);
}
