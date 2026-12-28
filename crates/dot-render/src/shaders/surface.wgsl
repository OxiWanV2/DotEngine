@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var depth_map: texture_2d<f32>;
@group(0) @binding(2) var source_map: texture_2d<u32>;
@group(0) @binding(3) var albedo_map: texture_2d<f32>;
@group(0) @binding(4) var normal_map: texture_2d<f32>;
@group(0) @binding(5) var surface_map: texture_2d<f32>;

fn source_pixel(pixel: vec2i) -> vec2i {
    let code = i32(textureLoad(source_map, pixel, 0).r);
    return pixel + vec2i(code % 5 - 2, code / 5 - 2);
}

// Direction du regard, de longueur telle que sa composante vers l'avant vaille un.
fn view_ray(pixel: vec2f) -> vec3f {
    let ndc = vec2f(pixel.x / view.size.x * 2.0 - 1.0, 1.0 - pixel.y / view.size.y * 2.0);
    if (view.flags & VIEW_FLAT) != 0u {
        return view.forward.xyz;
    }
    return view.forward.xyz + view.right.xyz * view.right.w * ndc.x + view.up.xyz * view.up.w * ndc.y;
}

// Position relative à la caméra.
fn position_at(pixel: vec2f, depth: f32) -> vec3f {
    if (view.flags & VIEW_FLAT) != 0u {
        let ndc = vec2f(pixel.x / view.size.x * 2.0 - 1.0, 1.0 - pixel.y / view.size.y * 2.0);
        let along = (1.0 - depth * 2.0) * view.reach;
        return view.forward.xyz * along
            + view.right.xyz * view.right.w * ndc.x
            + view.up.xyz * view.up.w * ndc.y;
    }
    return view_ray(pixel) * (view.near / depth);
}
