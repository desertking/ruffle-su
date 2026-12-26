struct Filter {
    dir_x: f32,
    dir_y: f32,
    tap_count: f32,
    bias: f32,
    taps: array<vec4<f32>, 9>,
}

@group(0) @binding(0) var texture: texture_2d<f32>;
@group(0) @binding(1) var texture_sampler: sampler;

@group(0) @binding(2) var<uniform> filter_args: Filter;

@vertex
fn main_vertex(in: filter__VertexInput) -> filter__VertexOutput {
    return filter__main_vertex(in);
}

@fragment
fn main_fragment(in: filter__VertexOutput) -> @location(0) vec4<f32> {
    let direction = vec2<f32>(filter_args.dir_x, filter_args.dir_y);
    let tap_count = i32(filter_args.tap_count);

    var total = vec4<f32>(0.0);
    for (var i = 0; i < tap_count; i++) {
        let taps = filter_args.taps[i];
        total += textureSampleLevel(texture, texture_sampler, in.uv + direction * taps.x, 0.0) * taps.y;
        total += textureSampleLevel(texture, texture_sampler, in.uv + direction * taps.z, 0.0) * taps.w;
    }

    let result = total * 255.0;
    let bias = select(vec4<f32>(filter_args.bias), vec4<f32>(0.0), result >= vec4<f32>(254.99));
    return max(floor(result - bias + 0.01), vec4<f32>(0.0)) / 255.0;
}
