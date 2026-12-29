//! Les vrais haut-parleurs, sans un bruit.
#![cfg(feature = "output")]

use std::time::{Duration, Instant};

use dot_audio::{Audio, Play, Sound};

const FRAME: Duration = Duration::from_millis(10);

#[test]
#[ignore = "demande des haut-parleurs"]
fn les_haut_parleurs_s_ouvrent_sans_bloquer_le_jeu() {
    let start = Instant::now();
    let mut audio = Audio::open();
    audio.volume = 0.0;
    let mut slowest = start.elapsed();
    let mut turn = |audio: &mut Audio| {
        let start = Instant::now();
        audio.update(FRAME.as_secs_f32());
        slowest = slowest.max(start.elapsed());
        std::thread::sleep(FRAME);
    };
    while !audio.is_audible() {
        assert!(start.elapsed() < Duration::from_secs(5), "aucun haut-parleur");
        turn(&mut audio);
    }
    let voice = audio.play(Play::new(&Sound::mono(48_000, vec![0.5; 24_000])));
    let playing = Instant::now();
    while audio.is_playing(voice) {
        assert!(playing.elapsed() < Duration::from_secs(3), "le son n'avance pas");
        turn(&mut audio);
    }
    let lasted = playing.elapsed().as_secs_f32();
    assert!((0.4..0.9).contains(&lasted), "{lasted} s au lieu de 0,5");
    assert!(slowest < Duration::from_millis(50), "une image a attendu {slowest:?}");
}
