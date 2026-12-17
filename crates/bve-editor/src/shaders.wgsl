// openBVE editor WGSL: instanced lit mesh pipeline and camera-relative line
// overlays. All instance matrices are f64-constructed on the CPU in
// camera-relative right-handed space and cast to f32; vertices are already
// LH -> RH converted once at upload (z negated, winding reversed).

struct Globals {
    view_proj: mat4x4<f32>,
    sun_dir: vec4<f32>,
    sun_color: vec4<f32>,
    ambient: vec4<f32>,
    sky_right: vec4<f32>,
    sky_up: vec4<f32>,
    sky_forward: vec4<f32>,
    fog: vec4<f32>,
    params: vec4<f32>,
    extra: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;

struct Material {
    diffuse: vec4<f32>,
    emissive: vec4<f32>,
    // x: alpha cutout threshold (0 = none), y: 1.0 for additive output,
    // z/w: reserved.
    params: vec4<f32>,
    extra: vec4<f32>,
};

@group(1) @binding(0) var<uniform> material: Material;

@group(2) @binding(0) var texture_diffuse: texture_2d<f32>;
@group(2) @binding(1) var sampler_diffuse: sampler;

struct MeshVertexInput {
    @location(0) model_0: vec4<f32>,
    @location(1) model_1: vec4<f32>,
    @location(2) model_2: vec4<f32>,
    @location(3) model_3: vec4<f32>,
    @location(4) tint: vec4<f32>,
    @location(5) position: vec3<f32>,
    @location(6) normal: vec3<f32>,
    @location(7) uv: vec2<f32>,
    @location(8) uv_bias: vec4<f32>,
    @location(9) inv_radius: f32,
    @location(10) block_length: f32,
};

struct MeshVertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) tint: vec4<f32>,
    @location(3) local_x: f32,
};

@vertex
fn vs_mesh(input: MeshVertexInput) -> MeshVertexOutput {
    let model = mat4x4<f32>(
        input.model_0,
        input.model_1,
        input.model_2,
        input.model_3,
    );
    var local = input.position;
    if input.inv_radius != 0.0 {
        // LH forward is -Z here. Use the horizontal chord (excluding grade).
        // Rationalize the difference of circle ordinates to avoid cancellation.
        let t = clamp(-local.z / input.block_length, 0.0, 1.0);
        let chord = length(input.model_2.xz) * input.block_length;
        let k = input.inv_radius;
        let h = 0.5 * chord * k;
        let u = (2.0 * t - 1.0) * h;
        let denom = sqrt(max(0.0, 1.0 - u*u)) + sqrt(max(0.0, 1.0 - h*h));
        local.x -= k * chord * chord * t * (1.0 - t) / max(denom, 0.00001);
    }
    let world_position = model * vec4<f32>(local, 1.0);
    var output: MeshVertexOutput;
    output.clip_position = globals.view_proj * world_position;
    // Chord fitting scales local Z independently. Use the cofactor matrix
    // (inverse transpose up to scale) before fragment normalization.
    let x = input.model_0.xyz;
    let y = input.model_1.xyz;
    let z = input.model_2.xyz;
    let cofactors = mat3x3<f32>(cross(y, z), cross(z, x), cross(x, y));
    output.world_normal = (cofactors * input.normal) * sign(dot(x, cofactors[0]));
    output.uv = input.uv + input.uv_bias.xy;
    output.clip_position.z *= 1.0 - input.uv_bias.z;
    output.local_x = input.position.x;
    output.tint = input.tint;
    return output;
}

fn to_srgb(v: vec3<f32>) -> vec3<f32> {
    return select(1.055 * pow(v, vec3(1.0/2.4)) - 0.055, 12.92*v, v <= vec3(0.0031308));
}

fn to_linear(v: vec3<f32>) -> vec3<f32> {
    return select(pow((v+0.055)/1.055, vec3(2.4)), v/12.92, v <= vec3(0.04045));
}

struct SkyRay {
    @builtin(position) clip: vec4<f32>,
    @location(0) ray: vec3<f32>,
};

@vertex
fn vs_sky(@builtin(vertex_index) index: u32) -> SkyRay {
    let xy = array(vec2(-1.,-1.),vec2(3.,-1.),vec2(-1.,3.))[index];
    return SkyRay(vec4(xy,1.,1.), globals.sky_forward.xyz + xy.x * globals.sky_right.xyz + xy.y * globals.sky_up.xyz);
}

@fragment
fn fs_sky(input: SkyRay) -> @location(0) vec4<f32> {
    let ray = normalize(input.ray);
    if globals.extra.y < 0.5 {
        let gradient = mix(vec3(0.82,0.91,0.99), vec3(0.25,0.54,0.86), smoothstep(-0.12,0.77,ray.y));
        return vec4(to_linear(gradient), 1.);
    }
    // Intersect a unit-radius, camera-centred cylinder in native LH space.
    let repeats = globals.extra.x;
    let u = (atan2(ray.x,ray.z)/6.2831853 + 1./6.) * repeats;
    let size = vec2<f32>(textureDimensions(texture_diffuse));
    let height = select(0.75, 6.2831853*size.y/(repeats*size.x), globals.extra.z > 0.5);
    let v = 0.75 - ray.y / (max(length(ray.xz),0.0001)*height);
    let pad = 0.5 / size.y;
    return vec4(textureSampleLevel(texture_diffuse,sampler_diffuse,vec2(u,clamp(v,pad,1.-pad)),0.).rgb,1.);
}

@fragment
fn fs_mesh(
    input: MeshVertexOutput,
    @builtin(front_facing) front_facing: bool,
) -> @location(0) vec4<f32> {
    return shade_mesh(input, front_facing);
}

struct RailFragment {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

@fragment
fn fs_rail(input: MeshVertexOutput, @builtin(front_facing) front: bool) -> RailFragment {
    let color = shade_mesh(input, front);
    // At equal height the nearer track centre owns the surface. Limit
    // the penalty to 48 float epsilons, inside the dike/ground layers.
    // Interpolate signed X first so a single wide quad can span both sides.
    const FLOAT_EPSILON = 1.1920928955078125e-7;
    let apron = min(abs(input.local_x), 6.0) * (8.0 * FLOAT_EPSILON);
    return RailFragment(color, input.clip_position.z * (1.0 - apron));
}

fn shade_mesh(input: MeshVertexOutput, front_facing: bool) -> vec4<f32> {
    let sampled = textureSample(texture_diffuse, sampler_diffuse, input.uv);
    let base = sampled * material.diffuse * input.tint;
    let alpha = base.a;
    let threshold = material.params.x;
    if (threshold > 0.0 && alpha < threshold) {
        discard;
    }

    var lambert = 1.0;
    if dot(input.world_normal,input.world_normal) > 1e-12 {
        let normal = normalize(input.world_normal) * select(-1.,1.,front_facing);
        lambert = max(dot(normal,globals.sun_dir.xyz),0.);
    }
    // Fixed-function MODULATE clamps illumination before applying texture.
    let irradiance = globals.ambient.rgb + globals.sun_color.rgb * lambert + material.emissive.rgb;
    let daylight = clamp(irradiance,vec3(0.),vec3(1.));
    let light = clamp(select(daylight,vec3(1.),globals.params.y > 0.5) * globals.params.x,vec3(0.),vec3(1.5));
    var lit = to_linear(clamp(to_srgb(sampled.rgb)*material.diffuse.rgb*input.tint.rgb*light,vec3(0.),vec3(1.)));

    if globals.params.w > globals.params.z {
        let distance = 1.0 / max(input.clip_position.w, 1e-8);
        let amount = saturate((distance - globals.params.z) / (globals.params.w - globals.params.z));
        let fog = select(to_linear(globals.fog.rgb), vec3(0.), material.params.y > 0.5);
        lit = mix(lit, fog, amount);
    }
    if (material.params.y > 0.5) {
        // Additive (One, One): premultiply by alpha so cut-out pixels add
        // nothing and soft glows fade.
        return vec4<f32>(lit * alpha, alpha);
    }
    return vec4<f32>(lit, alpha);
}

struct LineVertexInput {
    @location(0) position: vec3<f32>,
    @location(1) color: vec4<f32>,
};

struct LineVertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_line(input: LineVertexInput) -> LineVertexOutput {
    var output: LineVertexOutput;
    output.clip_position = globals.view_proj * vec4<f32>(input.position, 1.0);
    output.color = input.color;
    return output;
}

@fragment
fn fs_line(input: LineVertexOutput) -> @location(0) vec4<f32> {
    return input.color;
}
