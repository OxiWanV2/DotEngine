//! Ce qu'entendrait un joueur, mesuré sur le son produit.
#![allow(clippy::unwrap_used)]

use std::f32::consts::TAU;

use dot_audio::{Audio, Bus, Listener, MAX_VOICES, Play, Room, Sound, Synth};
use glam::{DVec3, Quat, Vec3};

const RATE: u32 = 48_000;
/// Retard du mélange, qui regarde un bloc plus loin pour prévoir les éclats.
const AHEAD: usize = 128;

fn sine(pitch: f32, seconds: f32) -> Sound {
    let count = (seconds * RATE as f32) as usize;
    let wave = |index: usize| (index as f32 / RATE as f32 * pitch * TAU).sin() * 0.5;
    Sound::mono(RATE, (0..count).map(wave).collect())
}

fn audio() -> Audio {
    let mut audio = Audio::silent();
    audio.record();
    audio
}

/// Fait passer le temps image par image et rend ce qui s'est entendu, oreille par oreille.
fn listen(audio: &mut Audio, seconds: f32) -> [Vec<f32>; 2] {
    (0..(seconds * 60.0).round() as u32).for_each(|_| audio.update(1.0 / 60.0));
    let sound = audio.take_recording();
    [0, 1].map(|ear| sound.samples().iter().skip(ear).step_by(2).copied().collect())
}

fn power(heard: &[f32]) -> f32 {
    (heard.iter().map(|value| value * value).sum::<f32>() / heard.len().max(1) as f32).sqrt()
}

/// Plus grand saut entre deux instants : un claquement s'y voit.
fn harshest(heard: &[f32]) -> f32 {
    heard.windows(2).map(|pair| (pair[1] - pair[0]).abs()).fold(0.0, f32::max)
}

fn pitch(heard: &[f32]) -> f32 {
    let rises = heard.windows(2).filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0).count();
    rises as f32 * RATE as f32 / heard.len() as f32
}

#[test]
fn un_son_simple_ressort_intact() {
    let sound = sine(440.0, 0.3);
    let mut audio = audio();
    let voice = audio.play(Play::new(&sound));
    let [left, right] = listen(&mut audio, 0.5);
    assert_eq!(left, right);
    for (index, value) in sound.samples().iter().enumerate() {
        assert!((left[index + AHEAD] - value).abs() < 1.0e-5, "instant {index}");
    }
    assert!(power(&left[AHEAD + sound.len() + 10..]) < 1.0e-6);
    audio.update(0.0);
    assert!(!audio.is_playing(voice) && audio.is_empty());
}

#[test]
fn un_son_a_droite_arrive_a_l_oreille_droite_d_abord() {
    let mut audio = audio();
    let click = Sound::mono(RATE, (0..400).map(|index| (-(index as f32) * 0.02).exp()).collect());
    audio.play(Play::new(&click).at(DVec3::new(3.0, 0.0, 0.0)));
    let [left, right] = listen(&mut audio, 0.1);
    assert!(power(&right) > power(&left) * 2.0);
    let start = |heard: &[f32]| {
        let peak = heard.iter().copied().fold(0.0, f32::max);
        heard.iter().position(|value| *value > peak * 0.3).unwrap()
    };
    let late = start(&left) - start(&right);
    assert!((20..40).contains(&late), "{late} instants d'écart");

    // Se retourner échange les oreilles.
    audio.listener.rotation = Quat::from_rotation_y(std::f32::consts::PI);
    audio.update(0.0);
    audio.play(Play::new(&click).at(DVec3::new(3.0, 0.0, 0.0)));
    let [left, right] = listen(&mut audio, 0.1);
    assert!(power(&left) > power(&right) * 2.0);
}

#[test]
fn un_son_s_eteint_avec_la_distance() {
    let sound = sine(300.0, 0.2);
    let mut last = f32::INFINITY;
    for distance in [1.0, 2.0, 4.0, 10.0, 30.0, 59.0] {
        let mut audio = audio();
        audio.play(Play::new(&sound).at(DVec3::new(0.0, 0.0, -distance)).reach(2.0, 60.0));
        let heard = power(&listen(&mut audio, 0.2)[0]);
        assert!(heard < last || distance == 2.0, "à {distance} m : {heard} après {last}");
        last = heard;
    }
    let mut audio = audio();
    audio.play(Play::new(&sound).at(DVec3::new(0.0, 61.0, 0.0)).reach(2.0, 60.0));
    assert_eq!(power(&listen(&mut audio, 0.2)[0]), 0.0);
}

#[test]
fn en_2d_la_profondeur_ne_compte_pas() {
    let sound = sine(300.0, 0.2);
    let heard = |depth: Option<f32>| {
        let mut audio = audio();
        audio.listener = Listener { depth, ..Listener::default() };
        audio.play(Play::new(&sound).at(DVec3::new(0.0, 0.5, -400.0)));
        power(&listen(&mut audio, 0.2)[0])
    };
    assert!(heard(None) == 0.0 && heard(Some(10.0)) > 0.1);
}

#[test]
fn une_boucle_ne_claque_pas_a_sa_reprise() {
    let mut audio = audio();
    let voice = audio.play(Play::new(&sine(440.0, 0.25)).looped());
    let [left, _] = listen(&mut audio, 2.0);
    let smooth = 0.5 * 440.0 * TAU / RATE as f32;
    assert!(harshest(&left[AHEAD..]) < smooth * 1.01, "{}", harshest(&left));
    assert!(audio.is_playing(voice));
    audio.stop(voice, 0.2);
    assert!(!audio.is_playing(voice));
    let [left, _] = listen(&mut audio, 0.5);
    assert!(harshest(&left) < smooth * 1.05 && power(&left[14_000..]) == 0.0);
    audio.update(0.0);
    assert_eq!(audio.len(), 0);
}

#[test]
fn les_reglages_glissent_sans_claquer() {
    let mut audio = audio();
    let voice = audio.play(Play::new(&sine(200.0, 1.0)).looped().at(DVec3::new(-2.0, 0.0, 0.0)));
    listen(&mut audio, 0.2);
    for step in 0..20 {
        let play = audio.get_mut(voice).unwrap();
        play.place = Some(DVec3::new(if step % 2 == 0 { 2.0 } else { -2.0 }, 0.0, 0.0));
        play.volume = if step % 3 == 0 { 0.1 } else { 1.0 };
        let heard = listen(&mut audio, 0.05);
        let smooth = 0.5 * 200.0 * TAU / RATE as f32;
        for heard in heard {
            assert!(harshest(&heard) < smooth * 2.5, "{} contre {smooth}", harshest(&heard));
        }
    }
}

#[test]
fn un_son_qui_approche_monte_puis_redescend() {
    let sound = sine(500.0, 0.5);
    let heard = |speed: f32| {
        let mut audio = audio();
        let place = DVec3::new(0.0, 0.0, -20.0);
        audio.play(Play {
            velocity: Vec3::new(0.0, 0.0, speed),
            ..Play::new(&sound).at(place).looped()
        });
        pitch(&listen(&mut audio, 0.5)[0][2000..])
    };
    let (coming, still, leaving) = (heard(34.0), heard(0.0), heard(-34.0));
    assert!((still - 500.0).abs() < 5.0, "{still}");
    assert!((coming - 555.0).abs() < 8.0 && (leaving - 455.0).abs() < 8.0, "{coming} {leaving}");
}

#[test]
fn trop_de_bruit_ne_sature_jamais() {
    let mut audio = audio();
    for index in 0..60 {
        audio.play(Play::new(&sine(90.0 + index as f32 * 13.0, 0.5)).volume(3.0));
    }
    let [left, _] = listen(&mut audio, 0.4);
    let peak = left.iter().fold(0.0f32, |peak, value| peak.max(value.abs()));
    assert!((0.7..0.98).contains(&peak), "{peak}");
}

#[test]
fn les_sons_les_plus_faibles_cedent_leur_place() {
    let sound = sine(300.0, 1.0);
    let mut audio = audio();
    let quiet = audio.play(Play::new(&sound).volume(0.05));
    let others: Vec<_> =
        (1..MAX_VOICES).map(|_| audio.play(Play::new(&sound).volume(0.5))).collect();
    let ignored = audio.play(Play::new(&sound).volume(0.01));
    assert!(audio.is_playing(quiet) && !audio.is_playing(ignored));
    let loud = audio.play(Play::new(&sound));
    assert!(audio.is_playing(loud) && !audio.is_playing(quiet));
    assert!(others.iter().all(|voice| audio.is_playing(*voice)));
    listen(&mut audio, 1.5);
    assert_eq!(audio.len(), 0);
}

#[test]
fn la_pause_reprend_ou_elle_s_est_arretee() {
    let sound = sine(300.0, 0.5);
    let mut audio = audio();
    let music = audio.play(Play::new(&sound).on(Bus::Music));
    let menu = audio.play(Play::new(&sine(700.0, 3.0)).volume(0.0).on(Bus::Interface));
    listen(&mut audio, 0.25);
    audio.pause(Bus::Music, true);
    listen(&mut audio, 0.2);
    assert_eq!(power(&listen(&mut audio, 1.0)[0]), 0.0);
    assert!(audio.is_playing(music) && audio.is_playing(menu));
    audio.pause(Bus::Music, false);
    let [rest, _] = listen(&mut audio, 1.0);
    let heard = rest.iter().filter(|value| value.abs() > 1.0e-3).count() as f32 / RATE as f32;
    assert!((0.05..0.27).contains(&heard), "encore {heard} s");
    assert!(!audio.is_playing(music));
}

#[test]
fn les_volumes_se_multiplient() {
    let sound = sine(300.0, 0.5);
    let mut audio = audio();
    audio.volume = 0.5;
    audio.set_volume(Bus::Music, 0.5);
    audio.play(Play::new(&sound).on(Bus::Music).looped());
    listen(&mut audio, 0.3);
    let quiet = power(&listen(&mut audio, 0.3)[0]);
    assert!((quiet / (0.5 * 0.5f32.sqrt()) - 0.25).abs() < 0.01, "{quiet}");
}

#[test]
fn l_echo_dure_le_temps_demande() {
    let burst = Synth::thud(1.0).render();
    let play = || Play::new(&burst).at(DVec3::new(0.0, 0.0, -1.0));
    let tail = |room: Room, from: f32| {
        let mut audio = audio();
        audio.room = room;
        audio.update(0.1);
        audio.play(play());
        listen(&mut audio, from);
        power(&listen(&mut audio, 0.2)[0])
    };
    assert_eq!(tail(Room::OPEN, 0.6), 0.0);
    let hall = Room { decay: 2.0, ..Room::HALL };
    let (early, late, over) = (tail(hall, 0.4), tail(hall, 1.4), tail(hall, 3.4));
    assert!(early > 1.0e-3 && late < early * 0.2 && late > 0.0, "{early} puis {late}");
    assert!(over < early * 1.0e-3, "{over}");
}

#[test]
fn l_echo_ne_s_emballe_pas() {
    for size in [1.0, 3.0, 17.0, 120.0, 1.0e9] {
        let mut audio = audio();
        audio.room = Room { size, decay: 1.0e9, wet: 1.0 };
        audio.play(Play::new(&sine(220.0, 1.0)).at(DVec3::ZERO));
        let first = power(&listen(&mut audio, 2.0)[0]);
        listen(&mut audio, 4.0);
        let after = power(&listen(&mut audio, 1.0)[0]);
        assert!(after.is_finite() && after < first * 1.5, "{size} m : {first} puis {after}");
    }
}

#[test]
fn un_mur_etouffe_les_aigus() {
    let heard = |pitch: f32, muffle: f32| {
        let mut audio = audio();
        audio.play(Play::new(&sine(pitch, 0.3)).muffled(muffle));
        power(&listen(&mut audio, 0.3)[0])
    };
    assert!((heard(8000.0, 0.0) / heard(100.0, 0.0) - 1.0).abs() < 0.02);
    assert!(heard(8000.0, 1.0) < heard(8000.0, 0.0) * 0.1);
    assert!(heard(100.0, 1.0) > heard(100.0, 0.0) * 0.8);
}

#[test]
fn des_reglages_absurdes_ne_cassent_rien() {
    let sound = sine(300.0, 0.1);
    let mut audio = audio();
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0, f32::MAX, f32::MIN] {
        let id = audio.play(Play {
            volume: bad,
            pitch: bad,
            velocity: Vec3::splat(bad),
            near: bad,
            far: bad,
            muffle: bad,
            echo: bad,
            pan: bad,
            start: bad,
            place: Some(DVec3::splat(f64::from(bad))),
            ..Play::new(&sound)
        });
        audio.listener.position = DVec3::splat(f64::from(bad));
        audio.room = Room { size: bad, decay: bad, wet: bad };
        audio.volume = bad;
        audio.update(bad);
        audio.stop(id, bad);
    }
    audio.volume = 1.0;
    audio.listener = Listener::default();
    audio.room = Room::OPEN;
    let sound = sine(300.0, 1.0);
    audio.play(Play::new(&sound));
    let [left, right] = listen(&mut audio, 1.0);
    assert!(left.iter().chain(&right).all(|value| value.is_finite() && value.abs() <= 1.0));
    assert!(power(&left) > 0.1);
}

#[test]
fn les_sons_fabriques_s_entendent_sans_saturer() {
    let all = [
        Synth::thud(0.1),
        Synth::thud(1.0),
        Synth::thud(500.0),
        Synth::step(),
        Synth::jump(),
        Synth::chime(),
        Synth::click(),
        Synth::hurt(),
        Synth::explosion(),
        Synth::laser(),
    ];
    for synth in all {
        let sound = synth.render();
        let peak = sound.samples().iter().fold(0.0f32, |peak, value| peak.max(value.abs()));
        assert!((0.1..1.0).contains(&peak), "{synth:?} : {peak}");
        assert!(sound.seconds() < 4.0 && sound.samples().last().unwrap().abs() < 0.01);
        assert_eq!(sound.samples(), synth.render().samples());
    }
    let odd = Synth { pitch: f32::NAN, decay: f32::INFINITY, soften: -3.0, ..Synth::default() };
    assert!(odd.render().samples().iter().all(|value| value.is_finite()));
}

#[test]
fn une_boucle_raccordee_ne_claque_pas() {
    // Une note coupée n'importe où saute à chaque tour, sauf si sa fin se fond dans son début.
    let note = sine(333.0, 0.2005);
    let jump = |sound: &Sound| {
        let mut audio = audio();
        audio.play(Play::new(sound).looped());
        let [left, _] = listen(&mut audio, 1.0);
        let steps = left.windows(2).skip(AHEAD).map(|pair| (pair[1] - pair[0]).abs());
        steps.fold(0.0f32, f32::max)
    };
    let steepest = 0.5 * 333.0 * TAU / RATE as f32;
    assert!(jump(&note) > steepest * 4.0);
    let joined = note.seamless(0.05);
    assert_eq!(joined.len(), note.len() - RATE as usize / 20);
    assert!(jump(&joined) < steepest * 1.6, "{} {steepest}", jump(&joined));
    assert_eq!(note.seamless(-1.0).samples(), note.samples());
    assert!(note.seamless(9.0).len() >= note.len() / 2);
}

#[test]
fn un_ralenti_epargne_la_musique() {
    let mut audio = audio();
    audio.speed = 0.5;
    let noise = audio.play(Play::new(&sine(440.0, 0.4)));
    let music = audio.play(Play::new(&sine(440.0, 0.4)).on(Bus::Music));
    listen(&mut audio, 0.5);
    assert!(audio.is_playing(noise));
    assert!(!audio.is_playing(music));
    listen(&mut audio, 0.5);
    assert!(!audio.is_playing(noise));
}
