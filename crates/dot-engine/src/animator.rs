use std::borrow::Cow;

use dot_core::pose::{Joint, pose_matrices, rest_joints, sample_clip};
use glam::Affine3A;

use crate::models::ModelInfo;

/// Durée du fondu entre deux animations, en secondes.
const FADE: f32 = 0.15;

#[derive(Clone, Debug, PartialEq)]
struct Playing {
    clip: Cow<'static, str>,
    time: f32,
}

#[derive(Clone, Debug, PartialEq)]
struct Leaving {
    playing: Option<Playing>,
    age: f32,
    duration: f32,
}

/// Joue les animations d'un modèle et règle ses groupes à la main.
#[derive(Clone, Debug, PartialEq)]
pub struct Animator {
    pub speed: f32,
    playing: Option<Playing>,
    leaving: Option<Leaving>,
    adjusted: Vec<(u16, Joint)>,
    is_over: bool,
}

impl Default for Animator {
    fn default() -> Self {
        Self { speed: 1.0, playing: None, leaving: None, adjusted: Vec::new(), is_over: false }
    }
}

impl Animator {
    /// Passe à une animation en fondu. Sans effet si elle est déjà en cours.
    pub fn play(&mut self, clip: impl Into<Cow<'static, str>>) {
        self.fade_to(clip, FADE);
    }

    pub fn fade_to(&mut self, clip: impl Into<Cow<'static, str>>, duration: f32) {
        let clip = clip.into();
        if self.is_playing(&clip) {
            return;
        }
        self.leave(duration);
        self.playing = Some(Playing { clip, time: 0.0 });
    }

    /// Reprend une animation du début, même si elle est en cours.
    pub fn restart(&mut self, clip: impl Into<Cow<'static, str>>) {
        let clip = clip.into();
        self.leave(FADE);
        self.playing = Some(Playing { clip, time: 0.0 });
    }

    /// Revient à la pose de repos.
    pub fn stop(&mut self) {
        if self.playing.is_some() {
            self.leave(FADE);
        }
    }

    pub fn is_playing(&self, clip: &str) -> bool {
        self.playing.as_ref().is_some_and(|playing| playing.clip == clip)
    }

    /// Vrai une fois terminée une animation qui ne boucle pas.
    pub fn is_over(&self) -> bool {
        self.is_over
    }

    /// Ajoute un réglage à celui de l'animation, par exemple pour tourner une tête vers une cible.
    /// Le numéro d'un groupe vient de [`ModelInfo::group`].
    pub fn adjust(&mut self, group: u16, joint: Joint) {
        match self.adjusted.iter_mut().find(|(known, _)| *known == group) {
            Some((_, current)) => *current = joint,
            None => self.adjusted.push((group, joint)),
        }
    }

    pub fn relax(&mut self, group: u16) {
        self.adjusted.retain(|(known, _)| *known != group);
    }

    fn leave(&mut self, duration: f32) {
        let playing = self.playing.take();
        self.is_over = false;
        self.leaving = (duration > 0.0).then_some(Leaving { playing, age: 0.0, duration });
    }

    pub(crate) fn advance(&mut self, delta: f32, info: &ModelInfo) {
        let moved = delta * self.speed;
        if let Some(playing) = &mut self.playing {
            playing.time += moved;
            let clip = info.clip(&playing.clip);
            self.is_over = clip.is_none_or(|clip| !clip.looping && playing.time >= clip.duration);
        }
        if let Some(leaving) = &mut self.leaving {
            leaving.age += delta;
            if let Some(playing) = &mut leaving.playing {
                playing.time += moved;
            }
            if leaving.age >= leaving.duration {
                self.leaving = None;
            }
        }
    }

    /// Vrai tant que la pose change toute seule.
    pub(crate) fn is_moving(&self) -> bool {
        self.leaving.is_some() || (self.playing.is_some() && !self.is_over)
    }

    pub(crate) fn is_posed(&self) -> bool {
        self.playing.is_some() || self.leaving.is_some() || !self.adjusted.is_empty()
    }

    /// Matrices des groupes, `lag` secondes avant l'état du dernier pas.
    pub(crate) fn pose(&self, info: &ModelInfo, lag: f32) -> Vec<Affine3A> {
        let mut joints = rest_joints(&info.groups);
        let sample = |playing: &Option<Playing>, joints: &mut Vec<Joint>| {
            let found = playing.as_ref().and_then(|p| Some((info.clip(&p.clip)?, p.time)));
            if let Some((clip, time)) = found {
                sample_clip(clip, (time - lag * self.speed).max(0.0), joints);
            }
        };
        if let Some(leaving) = &self.leaving {
            let mut from = joints.clone();
            sample(&leaving.playing, &mut from);
            sample(&self.playing, &mut joints);
            let t = ((leaving.age - lag) / leaving.duration).clamp(0.0, 1.0);
            let eased = t * t * (3.0 - 2.0 * t);
            joints.iter_mut().zip(&from).for_each(|(to, from)| *to = from.blend(to, eased));
        } else {
            sample(&self.playing, &mut joints);
        }
        for (group, extra) in &self.adjusted {
            if let Some(joint) = joints.get_mut(usize::from(*group)) {
                joint.translation += extra.translation;
                joint.rotation = (joint.rotation * extra.rotation).normalize();
                joint.scale *= extra.scale;
            }
        }
        pose_matrices(&info.groups, &joints)
    }
}

#[cfg(test)]
mod tests {
    use dot_format::{Channel, Clip, Group, Interpolation, Key, Model, Track};
    use glam::{Quat, Vec3};

    use super::{Animator, Joint};
    use crate::models::ModelInfo;

    fn clip(name: &str, height: f32, looping: bool) -> Clip {
        let key = |time, y| Key { time, value: [0.0, y, 0.0, 0.0] };
        Clip {
            name: name.into(),
            duration: 1.0,
            looping,
            tracks: vec![Track {
                group: 1,
                channel: Channel::Translation,
                interpolation: Interpolation::Linear,
                keys: vec![key(0.0, 0.0), key(1.0, height)],
            }],
        }
    }

    fn info() -> ModelInfo {
        let mut model = Model::new();
        model.groups.push(Group { parent: Some(0), ..Group::new("bras") });
        model.clips = vec![clip("lever", 2.0, false), clip("boucle", 4.0, true)];
        ModelInfo::new(&model)
    }

    fn height(animator: &Animator, lag: f32) -> f32 {
        animator.pose(&info(), lag)[1].translation.y
    }

    #[test]
    fn une_animation_sans_boucle_s_arrete_sur_sa_derniere_pose() {
        let (info, mut animator) = (info(), Animator::default());
        animator.fade_to("lever", 0.0);
        animator.advance(0.5, &info);
        assert!((height(&animator, 0.0) - 1.0).abs() < 1.0e-5);
        assert!((height(&animator, 0.25) - 0.5).abs() < 1.0e-5);
        assert!(animator.is_moving() && !animator.is_over());
        animator.advance(3.0, &info);
        assert!(animator.is_over() && !animator.is_moving());
        assert!((height(&animator, 0.0) - 2.0).abs() < 1.0e-5);
    }

    #[test]
    fn le_fondu_passe_d_une_pose_a_l_autre_sans_saut() {
        let (info, mut animator) = (info(), Animator::default());
        animator.fade_to("lever", 0.0);
        animator.advance(2.0, &info);
        animator.fade_to("boucle", 0.2);
        let mut last = height(&animator, 0.0);
        assert!((last - 2.0).abs() < 1.0e-4);
        for _ in 0..40 {
            animator.advance(0.01, &info);
            let now = height(&animator, 0.0);
            assert!((now - last).abs() < 0.2, "{last} puis {now}");
            last = now;
        }
        assert!((last - 1.6).abs() < 1.0e-3);
    }

    #[test]
    fn un_reglage_a_la_main_s_ajoute_a_l_animation() {
        let (info, mut animator) = (info(), Animator::default());
        assert!(!animator.is_posed());
        let turn = Quat::from_rotation_y(1.0);
        let joint = Joint { translation: Vec3::Y, rotation: turn, scale: 1.0 };
        animator.adjust(1, joint);
        animator.adjust(1, joint);
        animator.fade_to("lever", 0.0);
        animator.advance(1.0, &info);
        let pose = animator.pose(&info, 0.0)[1];
        assert!((pose.translation.y - 3.0).abs() < 1.0e-5);
        assert!(pose.transform_vector3(Vec3::X).distance(turn * Vec3::X) < 1.0e-5);
        animator.relax(1);
        assert!((height(&animator, 0.0) - 2.0).abs() < 1.0e-5);
    }

    #[test]
    fn une_animation_inconnue_est_finie_d_avance() {
        let (info, mut animator) = (info(), Animator::default());
        animator.fade_to("absente", 0.0);
        animator.advance(0.1, &info);
        assert!(animator.is_over() && height(&animator, 0.0) == 0.0);
    }
}
