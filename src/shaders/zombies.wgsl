struct CameraUniform {
    view_projection: mat4x4<f32>,
};

@group(0) @binding(0)
var<uniform> camera: CameraUniform;

struct DiscInstanceInput {
    @location(0) center: vec3<f32>,
    @location(1) radius: f32,
    @location(2) color: vec3<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) local_coordinate: vec2<f32>,
    @location(1) color: vec3<f32>,
};

@vertex
fn vs_main(
    instance: DiscInstanceInput,
    @builtin(vertex_index) vertex_index: u32,
) -> VertexOutput {
    let corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(-1.0,  1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>( 1.0, -1.0),
    );
    let corner = corners[vertex_index];
    let world_position = instance.center
        + vec3<f32>(corner.x * instance.radius, 0.0, corner.y * instance.radius);

    var output: VertexOutput;
    output.clip_position = camera.view_projection * vec4<f32>(world_position, 1.0);
    output.local_coordinate = corner;
    output.color = instance.color;
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    if dot(input.local_coordinate, input.local_coordinate) > 1.0 {
        discard;
    }
    return vec4<f32>(input.color, 1.0);
}
