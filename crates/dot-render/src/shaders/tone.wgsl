// Courbe « Neutral » de Khronos sans son pied : les couleurs moyennes restent intactes et
// seules les hautes lumières sont comprimées.
const TONE_START = 0.76;
const TONE_FADE = 0.15;

struct Grade {
    exposure: f32,
    contrast: f32,
    saturation: f32,
    flags: u32,
    bloom: f32,
    vignette: f32,
    // Correction la plus forte que l'œil fait devant une scène claire, et part faite dans l'image.
    dimmest: f32,
    haste: f32,
}

const GRADE_TONE = 1u;
const GRADE_ENCODE = 2u;

fn tone(color: vec3f) -> vec3f {
    let peak = max(color.r, max(color.g, color.b));
    if peak <= TONE_START {
        return max(color, vec3f(0.0));
    }
    let room = 1.0 - TONE_START;
    let target_peak = 1.0 - room * room / (peak + room - TONE_START);
    // Seules les lumières très vives virent au blanc.
    let fade = 1.0 - 1.0 / (TONE_FADE * max(peak - target_peak - 1.0, 0.0) + 1.0);
    return mix(color * target_peak / peak, vec3f(target_peak), fade);
}

// Réciproque, pour qu'un point non éclairé garde sa couleur à l'écran.
fn untone(color: vec3f) -> vec3f {
    let peak = min(max(color.r, max(color.g, color.b)), 0.95);
    if peak <= TONE_START {
        return color;
    }
    let room = 1.0 - TONE_START;
    let wide = room * room / (1.0 - peak) - room + TONE_START;
    return color * wide / max(color.r, max(color.g, color.b));
}
