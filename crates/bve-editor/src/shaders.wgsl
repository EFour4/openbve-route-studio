// openBVE editor WGSL: instanced lit mesh pipeline and camera-relative line
// overlays. All instance matrices are f64-constructed on the CPU in
// camera-relative right-handed space and cast to f32; vertices are already
// LH -> RH converted once at upload (z negated, winding reversed).

struct Globals {
    view_proj: mat4x4<f32>,
    sun_dir: vec4<f32>,
    sun_color: vec4<f32>,
    ambient_sky: vec4<f32>,
    ambient_ground: vec4<f32>,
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
};

struct MeshVertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) tint: vec4<f32>,
};

@vertex
fn vs_mesh(input: MeshVertexInput) -> MeshVertexOutput {
    let model = mat4x4<f32>(
        input.model_0,
        input.model_1,
        input.model_2,
        input.model_3,
    );
    let world_position = model * vec4<f32>(input.position, 1.0);
    var output: MeshVertexOutput;
    output.clip_position = globals.view_proj * world_position;
    // Chord fitting scales local Z independently. Use the cofactor matrix
    // (inverse transpose up to scale) before fragment normalization.
    let x = input.model_0.xyz;
    let y = input.model_1.xyz;
    let z = input.model_2.xyz;
    let cofactors = mat3x3<f32>(cross(y, z), cross(z, x), cross(x, y));
    output.world_normal = (cofactors * input.normal) * sign(dot(x, cofactors[0]));
    output.uv = input.uv;
    output.tint = input.tint;
    return output;
}

@fragment
fn fs_mesh(
    input: MeshVertexOutput,
    @builtin(front_facing) front_facing: bool,
) -> @location(0) vec4<f32> {
    let sampled = textureSample(texture_diffuse, sampler_diffuse, input.uv);
    let base = sampled * material.diffuse * input.tint;
    let alpha = base.a;
    let threshold = material.params.x;
    if (threshold > 0.0 && alpha < threshold) {
        discard;
    }

    var normal = normalize(input.world_normal);
    if (!front_facing) {
        normal = -normal;
    }
    let hemisphere = mix(
        globals.ambient_ground.rgb,
        globals.ambient_sky.rgb,
        normal.y * 0.5 + 0.5,
    );
    let sun = max(dot(normal, normalize(globals.sun_dir.xyz)), 0.0);
    let lighting = hemisphere + globals.sun_color.rgb * sun;
    let lit = base.rgb * lighting + material.emissive.rgb;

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
