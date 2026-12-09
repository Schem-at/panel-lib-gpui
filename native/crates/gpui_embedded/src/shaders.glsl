// GLSL 1.50 port of gpui's blade/shaders.wgsl (Apache-2.0, Zed Industries) for the embedded GL renderer.
// Instance data lives in an RGBA32F data texture (u_data); each program reads u_stride texels per instance
// starting at texel u_base. Positions are in device pixels with a top-left origin, like the WGSL original.

uniform vec2 u_viewport;
uniform sampler2D u_data;
uniform int u_base;
uniform int u_stride;
uniform int u_data_width;

const float M_PI_F = 3.1415926;
const vec3 GRAYSCALE_FACTORS = vec3(0.2126, 0.7152, 0.0722);

vec4 fetch(int instance, int k) {
    int idx = u_base + instance * u_stride + k;
    return texelFetch(u_data, ivec2(idx % u_data_width, idx / u_data_width), 0);
}

vec4 to_device_position_impl(vec2 position) {
    vec2 d = position / u_viewport * vec2(2.0, -2.0) + vec2(-1.0, 1.0);
    return vec4(d, 0.0, 1.0);
}
#ifdef VERTEX
vec2 unit_vertex() { return vec2(float(gl_VertexID & 1), float((gl_VertexID >> 1) & 1)); }
#endif
vec4 to_device_position(vec2 unit, vec4 bounds) { return to_device_position_impl(unit * bounds.zw + bounds.xy); }
vec4 distance_from_clip_rect_impl(vec2 position, vec4 clip) {
    vec2 tl = position - clip.xy;
    vec2 br = clip.xy + clip.zw - position;
    return vec4(tl.x, br.x, tl.y, br.y);
}
vec4 distance_from_clip_rect(vec2 unit, vec4 bounds, vec4 clip) {
    return distance_from_clip_rect_impl(unit * bounds.zw + bounds.xy, clip);
}

float fmod_t(float a, float b) { return a - b * trunc(a / b); }
float saturate(float x) { return clamp(x, 0.0, 1.0); }

vec3 srgb_to_linear(vec3 srgb) {
    bvec3 cutoff = lessThan(srgb, vec3(0.04045));
    vec3 higher = pow((srgb + vec3(0.055)) / vec3(1.055), vec3(2.4));
    vec3 lower = srgb / vec3(12.92);
    return mix(higher, lower, vec3(cutoff));
}
vec3 linear_to_srgb(vec3 lin) {
    bvec3 cutoff = lessThan(lin, vec3(0.0031308));
    vec3 higher = vec3(1.055) * pow(max(lin, vec3(0.0)), vec3(1.0 / 2.4)) - vec3(0.055);
    vec3 lower = lin * vec3(12.92);
    return mix(higher, lower, vec3(cutoff));
}
vec4 linear_to_srgba(vec4 c) { return vec4(linear_to_srgb(c.rgb), c.a); }
vec4 srgba_to_linear(vec4 c) { return vec4(srgb_to_linear(c.rgb), c.a); }

vec4 hsla_to_rgba(vec4 hsla) {
    float h = hsla.x * 6.0;
    float s = hsla.y;
    float l = hsla.z;
    float a = hsla.w;
    float c = (1.0 - abs(2.0 * l - 1.0)) * s;
    float x = c * (1.0 - abs(mod(h, 2.0) - 1.0));
    float m = l - c / 2.0;
    vec3 color = vec3(m);
    if (h >= 0.0 && h < 1.0) { color.r += c; color.g += x; }
    else if (h >= 1.0 && h < 2.0) { color.r += x; color.g += c; }
    else if (h >= 2.0 && h < 3.0) { color.g += c; color.b += x; }
    else if (h >= 3.0 && h < 4.0) { color.g += x; color.b += c; }
    else if (h >= 4.0 && h < 5.0) { color.r += x; color.b += c; }
    else { color.r += c; color.b += x; }
    return vec4(color, a);
}

vec4 linear_srgb_to_oklab(vec4 color) {
    float l = 0.4122214708 * color.r + 0.5363325363 * color.g + 0.0514459929 * color.b;
    float m = 0.2119034982 * color.r + 0.6806995451 * color.g + 0.1073969566 * color.b;
    float s = 0.0883024619 * color.r + 0.2817188376 * color.g + 0.6299787005 * color.b;
    float l_ = pow(max(l, 0.0), 1.0 / 3.0);
    float m_ = pow(max(m, 0.0), 1.0 / 3.0);
    float s_ = pow(max(s, 0.0), 1.0 / 3.0);
    return vec4(
        0.2104542553 * l_ + 0.7936177850 * m_ - 0.0040720468 * s_,
        1.9779984951 * l_ - 2.4285922050 * m_ + 0.4505937099 * s_,
        0.0259040371 * l_ + 0.7827717662 * m_ - 0.8086757660 * s_,
        color.a);
}
vec4 oklab_to_linear_srgb(vec4 color) {
    float l_ = color.r + 0.3963377774 * color.g + 0.2158037573 * color.b;
    float m_ = color.r - 0.1055613458 * color.g - 0.0638541728 * color.b;
    float s_ = color.r - 0.0894841775 * color.g - 1.2914855480 * color.b;
    float l = l_ * l_ * l_;
    float m = m_ * m_ * m_;
    float s = s_ * s_ * s_;
    return vec4(
        4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s,
        color.a);
}

vec4 over(vec4 below, vec4 above) {
    float alpha = above.a + below.a * (1.0 - above.a);
    vec3 color = (above.rgb * above.a + below.rgb * below.a * (1.0 - above.a)) / max(alpha, 1e-6);
    return vec4(color, alpha);
}

float gaussian(float x, float sigma) {
    return exp(-(x * x) / (2.0 * sigma * sigma)) / (sqrt(2.0 * M_PI_F) * sigma);
}
vec2 erf2(vec2 v) {
    vec2 s = sign(v);
    vec2 a = abs(v);
    vec2 r1 = 1.0 + (0.278393 + (0.230389 + (0.000972 + 0.078108 * a) * a) * a) * a;
    vec2 r2 = r1 * r1;
    return s - s / (r2 * r2);
}
float blur_along_x(float x, float y, float sigma, float corner, vec2 half_size) {
    float delta = min(half_size.y - corner - abs(y), 0.0);
    float curved = half_size.x - corner + sqrt(max(0.0, corner * corner - delta * delta));
    vec2 integral = 0.5 + 0.5 * erf2((x + vec2(-curved, curved)) * (sqrt(0.5) / sigma));
    return integral.y - integral.x;
}

// radii = (top_left, top_right, bottom_right, bottom_left)
float pick_corner_radius(vec2 center_to_point, vec4 radii) {
    if (center_to_point.x < 0.0) {
        return center_to_point.y < 0.0 ? radii.x : radii.w;
    } else {
        return center_to_point.y < 0.0 ? radii.y : radii.z;
    }
}
float quad_sdf_impl(vec2 corner_center_to_point, float corner_radius) {
    if (corner_radius == 0.0) {
        return max(corner_center_to_point.x, corner_center_to_point.y);
    }
    float signed_distance_to_inset_quad =
        length(max(vec2(0.0), corner_center_to_point)) +
        min(0.0, max(corner_center_to_point.x, corner_center_to_point.y));
    return signed_distance_to_inset_quad - corner_radius;
}
float quad_sdf(vec2 point, vec4 bounds, vec4 corner_radii) {
    vec2 half_size = bounds.zw / 2.0;
    vec2 center = bounds.xy + half_size;
    vec2 center_to_point = point - center;
    float corner_radius = pick_corner_radius(center_to_point, corner_radii);
    vec2 corner_to_point = abs(center_to_point) - half_size;
    vec2 corner_center_to_point = corner_to_point + corner_radius;
    return quad_sdf_impl(corner_center_to_point, corner_radius);
}

// Premultiplied output; blending is ONE, ONE_MINUS_SRC_ALPHA.
vec4 blend_color(vec4 color, float alpha_factor) {
    float alpha = color.a * alpha_factor;
    return vec4(color.rgb * alpha, alpha);
}

// Background: tag (0 solid, 1 linear gradient, 2 pattern slash), color space (0 srgb, 1 oklab)
struct Bg {
    float tag;
    float color_space;
    float angle;
    vec4 solid;
    vec4 c0;
    vec4 c1;
    float p0;
    float p1;
};

void prepare_gradient_color(Bg bg, out vec4 solid, out vec4 color0, out vec4 color1) {
    solid = vec4(0.0); color0 = vec4(0.0); color1 = vec4(0.0);
    if (bg.tag == 0.0 || bg.tag == 2.0) {
        solid = hsla_to_rgba(bg.solid);
    } else if (bg.tag == 1.0) {
        color0 = hsla_to_rgba(bg.c0);
        color1 = hsla_to_rgba(bg.c1);
        if (bg.color_space == 0.0) {
            color0 = linear_to_srgba(color0);
            color1 = linear_to_srgba(color1);
        } else if (bg.color_space == 1.0) {
            color0 = linear_srgb_to_oklab(color0);
            color1 = linear_srgb_to_oklab(color1);
        }
    }
}

vec4 gradient_color(Bg bg, vec2 position, vec4 bounds, vec4 solid_color, vec4 color0, vec4 color1) {
    vec4 background_color = vec4(0.0);
    if (bg.tag == 1.0) {
        float radians = (mod(bg.angle, 360.0) - 90.0) * M_PI_F / 180.0;
        vec2 direction = vec2(cos(radians), sin(radians));
        if (bounds.z > bounds.w) {
            direction.y *= bounds.w / bounds.z;
        } else {
            direction.x *= bounds.z / bounds.w;
        }
        vec2 half_size = bounds.zw / 2.0;
        vec2 center = bounds.xy + half_size;
        vec2 center_to_point = position - center;
        float t = dot(center_to_point, direction) / length(direction);
        if (abs(direction.x) > abs(direction.y)) {
            t = (t + half_size.x) / bounds.z;
        } else {
            t = (t + half_size.y) / bounds.w;
        }
        t = (t - bg.p0) / (bg.p1 - bg.p0);
        t = clamp(t, 0.0, 1.0);
        if (bg.color_space == 1.0) {
            background_color = oklab_to_linear_srgb(mix(color0, color1, t));
        } else {
            background_color = srgba_to_linear(mix(color0, color1, t));
        }
    } else if (bg.tag == 2.0) {
        float pattern_width = (bg.angle / 65535.0) / 255.0;
        float pattern_interval = fmod_t(bg.angle, 65535.0) / 255.0;
        float pattern_height = pattern_width + pattern_interval;
        float stripe_angle = M_PI_F / 4.0;
        float pattern_period = pattern_height * sin(stripe_angle);
        mat2 rotation = mat2(cos(stripe_angle), -sin(stripe_angle), sin(stripe_angle), cos(stripe_angle));
        vec2 relative_position = position - bounds.xy;
        vec2 rotated_point = rotation * relative_position;
        float pattern = fmod_t(rotated_point.x, pattern_period);
        float distance = min(pattern, pattern_period - pattern) - pattern_period * (pattern_width / pattern_height) / 2.0;
        background_color = solid_color;
        background_color.a *= saturate(0.5 - distance);
    } else {
        return solid_color;
    }
    return background_color;
}

#ifndef VERTEX
vec2 frag_position() { return vec2(gl_FragCoord.x, u_viewport.y - gl_FragCoord.y); }
#endif

#ifdef VERTEX
#define VARYING out
#else
#define VARYING in
#endif

// ======================================================================================== quads
#ifdef QUAD
// stride 10: bounds, content_mask, (tag, cs, angle, border_style), solid, c0, c1, (p0, p1), border_color, radii, widths
VARYING vec4 v_clip;
flat VARYING int v_id;
flat VARYING vec4 v_border_color;
flat VARYING vec4 v_solid;
flat VARYING vec4 v_color0;
flat VARYING vec4 v_color1;

Bg quad_bg(int id) {
    vec4 meta = fetch(id, 2);
    vec4 pcts = fetch(id, 6);
    return Bg(meta.x, meta.y, meta.z, fetch(id, 3), fetch(id, 4), fetch(id, 5), pcts.x, pcts.y);
}

#ifdef VERTEX
void main() {
    vec2 unit = unit_vertex();
    int id = gl_InstanceID;
    vec4 bounds = fetch(id, 0);
    gl_Position = to_device_position(unit, bounds);
    Bg bg = quad_bg(id);
    prepare_gradient_color(bg, v_solid, v_color0, v_color1);
    v_border_color = hsla_to_rgba(fetch(id, 7));
    v_id = id;
    v_clip = distance_from_clip_rect(unit, bounds, fetch(id, 1));
}
#else
out vec4 frag_color;

float corner_dash_velocity(float dv1, float dv2) {
    if (dv1 == 0.0) return dv2;
    if (dv2 == 0.0) return dv1;
    return min(dv1, dv2);
}
float dash_alpha(float t, float period, float len, float dash_velocity, float antialias_threshold) {
    float half_period = period / 2.0;
    float half_length = len / 2.0;
    float centered = fmod_t(t + half_period - half_length, period) - half_period;
    float signed_distance = abs(centered) - half_length;
    return saturate(antialias_threshold - signed_distance / dash_velocity);
}
float quarter_ellipse_sdf(vec2 point, vec2 radii) {
    vec2 circle_vec = point / radii;
    float unit_circle_sdf = length(circle_vec) - 1.0;
    return unit_circle_sdf * (radii.x + radii.y) * -0.5;
}

void main() {
    if (any(lessThan(v_clip, vec4(0.0)))) { frag_color = vec4(0.0); return; }
    int id = v_id;
    vec4 qbounds = fetch(id, 0);
    vec4 meta = fetch(id, 2);
    vec4 radii = fetch(id, 8);
    vec4 widths = fetch(id, 9); // top, right, bottom, left
    float border_style = meta.w;
    Bg bg = quad_bg(id);
    vec2 pos = frag_position();

    vec4 background_color = gradient_color(bg, pos, qbounds, v_solid, v_color0, v_color1);

    bool unrounded = radii.x == 0.0 && radii.w == 0.0 && radii.y == 0.0 && radii.z == 0.0;
    if (widths.x == 0.0 && widths.w == 0.0 && widths.y == 0.0 && widths.z == 0.0 && unrounded) {
        frag_color = blend_color(background_color, 1.0);
        return;
    }

    vec2 size = qbounds.zw;
    vec2 half_size = size / 2.0;
    vec2 point = pos - qbounds.xy;
    vec2 center_to_point = point - half_size;
    float antialias_threshold = 0.5;
    float corner_radius = pick_corner_radius(center_to_point, radii);
    vec2 border = vec2(
        center_to_point.x < 0.0 ? widths.w : widths.y,
        center_to_point.y < 0.0 ? widths.x : widths.z);
    vec2 reduced_border = vec2(
        border.x == 0.0 ? -antialias_threshold : border.x,
        border.y == 0.0 ? -antialias_threshold : border.y);
    vec2 corner_to_point = abs(center_to_point) - half_size;
    vec2 corner_center_to_point = corner_to_point + corner_radius;
    bool is_near_rounded_corner = corner_center_to_point.x >= 0.0 && corner_center_to_point.y >= 0.0;
    vec2 straight_border_inner_corner_to_point = corner_to_point + reduced_border;
    bool is_beyond_inner_straight_border =
        straight_border_inner_corner_to_point.x > 0.0 || straight_border_inner_corner_to_point.y > 0.0;
    bool is_within_inner_straight_border =
        straight_border_inner_corner_to_point.x < -antialias_threshold &&
        straight_border_inner_corner_to_point.y < -antialias_threshold;

    if (is_within_inner_straight_border && !is_near_rounded_corner) {
        frag_color = blend_color(background_color, 1.0);
        return;
    }

    float outer_sdf = quad_sdf_impl(corner_center_to_point, corner_radius);
    float inner_sdf = 0.0;
    if (corner_center_to_point.x <= 0.0 || corner_center_to_point.y <= 0.0) {
        inner_sdf = -max(straight_border_inner_corner_to_point.x, straight_border_inner_corner_to_point.y);
    } else if (is_beyond_inner_straight_border) {
        inner_sdf = -1.0;
    } else if (reduced_border.x == reduced_border.y) {
        inner_sdf = -(outer_sdf + reduced_border.x);
    } else {
        vec2 ellipse_radii = max(vec2(0.0), corner_radius - reduced_border);
        inner_sdf = quarter_ellipse_sdf(corner_center_to_point, ellipse_radii);
    }

    float border_sdf = max(inner_sdf, outer_sdf);
    vec4 color = background_color;
    if (border_sdf < antialias_threshold) {
        vec4 border_color = v_border_color;
        if (border_style == 1.0) {
            float t = 0.0;
            float max_t = 0.0;
            float dash_length_per_width = 2.0;
            float dash_gap_per_width = 1.0;
            float dash_period_per_width = dash_length_per_width + dash_gap_per_width;
            float dash_velocity = 0.0;
            float dv_numerator = 1.0 / dash_period_per_width;
            if (unrounded) {
                bool is_horizontal = corner_center_to_point.x < corner_center_to_point.y;
                vec2 dashed_border = vec2(max(widths.z, widths.x), max(widths.y, widths.w));
                float border_width = is_horizontal ? dashed_border.x : dashed_border.y;
                dash_velocity = dv_numerator / border_width;
                t = (is_horizontal ? point.x : point.y) * dash_velocity;
                max_t = (is_horizontal ? size.x : size.y) * dash_velocity;
            } else {
                float r_tr = radii.y; float r_br = radii.z; float r_bl = radii.w; float r_tl = radii.x;
                float w_t = widths.x; float w_r = widths.y; float w_b = widths.z; float w_l = widths.w;
                float dv_t = w_t <= 0.0 ? 0.0 : dv_numerator / w_t;
                float dv_r = w_r <= 0.0 ? 0.0 : dv_numerator / w_r;
                float dv_b = w_b <= 0.0 ? 0.0 : dv_numerator / w_b;
                float dv_l = w_l <= 0.0 ? 0.0 : dv_numerator / w_l;
                float s_t = (size.x - r_tl - r_tr) * dv_t;
                float s_r = (size.y - r_tr - r_br) * dv_r;
                float s_b = (size.x - r_br - r_bl) * dv_b;
                float s_l = (size.y - r_bl - r_tl) * dv_l;
                float cdv_tr = corner_dash_velocity(dv_t, dv_r);
                float cdv_br = corner_dash_velocity(dv_b, dv_r);
                float cdv_bl = corner_dash_velocity(dv_b, dv_l);
                float cdv_tl = corner_dash_velocity(dv_t, dv_l);
                float c_tr = r_tr * (M_PI_F / 2.0) * cdv_tr;
                float c_br = r_br * (M_PI_F / 2.0) * cdv_br;
                float c_bl = r_bl * (M_PI_F / 2.0) * cdv_bl;
                float c_tl = r_tl * (M_PI_F / 2.0) * cdv_tl;
                float upto_tr = s_t;
                float upto_r = upto_tr + c_tr;
                float upto_br = upto_r + s_r;
                float upto_b = upto_br + c_br;
                float upto_bl = upto_b + s_b;
                float upto_l = upto_bl + c_bl;
                float upto_tl = upto_l + s_l;
                max_t = upto_tl + c_tl;
                if (is_near_rounded_corner) {
                    float rad = atan(corner_center_to_point.y, corner_center_to_point.x);
                    float corner_t = rad * corner_radius;
                    if (center_to_point.x >= 0.0) {
                        if (center_to_point.y < 0.0) { dash_velocity = cdv_tr; t = upto_r - corner_t * dash_velocity; }
                        else { dash_velocity = cdv_br; t = upto_br + corner_t * dash_velocity; }
                    } else {
                        if (center_to_point.y >= 0.0) { dash_velocity = cdv_bl; t = upto_l - corner_t * dash_velocity; }
                        else { dash_velocity = cdv_tl; t = upto_tl + corner_t * dash_velocity; }
                    }
                } else {
                    bool is_horizontal = corner_center_to_point.x < corner_center_to_point.y;
                    if (is_horizontal) {
                        if (center_to_point.y < 0.0) { dash_velocity = dv_t; t = (point.x - r_tl) * dash_velocity; }
                        else { dash_velocity = dv_b; t = upto_bl - (point.x - r_bl) * dash_velocity; }
                    } else {
                        if (center_to_point.x < 0.0) { dash_velocity = dv_l; t = upto_tl - (point.y - r_tl) * dash_velocity; }
                        else { dash_velocity = dv_r; t = upto_r + (point.y - r_tr) * dash_velocity; }
                    }
                }
            }
            float dash_length = dash_length_per_width / dash_period_per_width;
            float desired_dash_gap = dash_gap_per_width / dash_period_per_width;
            max_t -= unrounded ? dash_length : 0.0;
            if (max_t >= 1.0) {
                float dash_count = floor(max_t);
                float dash_period = max_t / dash_count;
                border_color.a *= dash_alpha(t, dash_period, dash_length, dash_velocity, antialias_threshold);
            } else if (unrounded) {
                float dash_gap = max_t - dash_length;
                if (dash_gap > 0.0) {
                    float dash_period = dash_length + dash_gap;
                    border_color.a *= dash_alpha(t, dash_period, dash_length, dash_velocity, antialias_threshold);
                }
            }
        }
        vec4 blended_border = over(background_color, border_color);
        color = mix(background_color, blended_border, saturate(antialias_threshold - inner_sdf));
    }
    frag_color = blend_color(color, saturate(antialias_threshold - outer_sdf));
}
#endif
#endif

// ======================================================================================== shadows
#ifdef SHADOW
// stride 7: bounds (painted extent), radii, content_mask, color, (blur_radius, inset), shape_bounds, shape_radii.
// Port of gpui-pre-wgpu's shadow: an analytic blurred rounded rect (erf approximation) of the shape.
VARYING vec4 v_clip;
flat VARYING int v_id;
flat VARYING vec4 v_color;
flat VARYING vec4 v_shape;
flat VARYING vec4 v_r1;
flat VARYING vec4 v_exponent;
flat VARYING vec4 v_scale;

float erf7(float input_) {
    float x = clamp(input_, -10.0, 10.0) * (2.0 / sqrt(3.14159265358979));
    float xx = x * x;
    float y = x + (0.24295 + (0.03395 + 0.0104 * xx) * xx) * (x * xx);
    return y / sqrt(1.0 + y * y);
}
#ifdef VERTEX
void main() {
    vec2 unit = unit_vertex();
    int id = gl_InstanceID;
    vec4 bounds = fetch(id, 0);
    gl_Position = to_device_position(unit, bounds);
    v_color = hsla_to_rgba(fetch(id, 3));
    v_id = id;
    v_clip = distance_from_clip_rect(unit, bounds, fetch(id, 2));

    float sigma = fetch(id, 4).x;
    vec2 size = fetch(id, 5).zw;
    vec4 radii = fetch(id, 6);
    float s = max(sigma * sqrt(2.0), 1e-6);
    float s_inv = 1.0 / s;
    float min_edge = min(size.x, size.y);
    float r_max = 0.5 * min_edge;
    vec4 r0 = min(sqrt(radii * radii + 1.15 * 1.15 * s * s), vec4(r_max));
    vec4 r1 = min(sqrt(radii * radii + 4.0 * s * s), vec4(r_max));
    vec2 half_extent = 0.5 * s_inv * size;
    float delta = 1.25 * s * (exp(-half_extent.x * half_extent.x) - exp(-half_extent.y * half_extent.y));
    vec2 adjusted = vec2(size.x + min(delta, 0.0), size.y - max(delta, 0.0));
    vec4 peak = s_inv * 0.5 * (max(adjusted.x, adjusted.y) - 0.5 * radii);
    v_shape = vec4(0.5 * adjusted, s_inv, min_edge);
    v_r1 = r1;
    v_exponent = 2.0 * r1 / r0;
    v_scale = 0.5 * vec4(erf7(peak.x), erf7(peak.y), erf7(peak.z), erf7(peak.w));
}
#else
out vec4 frag_color;
void main() {
    if (any(lessThan(v_clip, vec4(0.0)))) { frag_color = vec4(0.0); return; }
    vec4 params = fetch(v_id, 4);
    vec4 shape_bounds = fetch(v_id, 5);
    vec2 pos = frag_position();
    float alpha;
    if (params.x == 0.0) {
        alpha = clamp(0.5 - quad_sdf(pos, shape_bounds, fetch(v_id, 6)), 0.0, 1.0);
    } else {
        vec2 ctp = pos - (shape_bounds.xy + shape_bounds.zw / 2.0);
        float r1 = pick_corner_radius(ctp, v_r1);
        float exponent = pick_corner_radius(ctp, v_exponent);
        float scale = pick_corner_radius(ctp, v_scale);
        float s_inv = v_shape.z;
        float min_edge = v_shape.w;
        vec2 p0 = abs(ctp) - (v_shape.xy - r1);
        vec2 p1 = max(p0, vec2(0.0));
        float d_pos = (p1.x > 0.0 && p1.y > 0.0) ? pow(pow(p1.x, exponent) + pow(p1.y, exponent), 1.0 / exponent) : p1.x + p1.y;
        float d = d_pos + min(max(p0.x, p0.y), 0.0) - r1;
        alpha = scale * (erf7(s_inv * (min_edge + d)) - erf7(s_inv * d));
    }
    if (params.y != 0.0) {
        // Inset: the complement of the blurred hole, clipped to the element.
        alpha = (1.0 - alpha) * clamp(0.5 - quad_sdf(pos, fetch(v_id, 0), fetch(v_id, 1)), 0.0, 1.0);
    }
    frag_color = blend_color(v_color, alpha);
}
#endif
#endif // SHADOW

// ======================================================================================== underlines
#ifdef UNDERLINE
// stride 4: bounds, content_mask, color, (thickness, wavy)
VARYING vec4 v_clip;
flat VARYING int v_id;
flat VARYING vec4 v_color;
#ifdef VERTEX
void main() {
    vec2 unit = unit_vertex();
    int id = gl_InstanceID;
    vec4 bounds = fetch(id, 0);
    gl_Position = to_device_position(unit, bounds);
    v_color = hsla_to_rgba(fetch(id, 2));
    v_id = id;
    v_clip = distance_from_clip_rect(unit, bounds, fetch(id, 1));
}
#else
out vec4 frag_color;
void main() {
    const float WAVE_FREQUENCY = 2.0;
    const float WAVE_HEIGHT_RATIO = 0.8;
    if (any(lessThan(v_clip, vec4(0.0)))) { frag_color = vec4(0.0); return; }
    vec4 bounds = fetch(v_id, 0);
    vec4 extra = fetch(v_id, 3);
    float thickness = extra.x;
    if (extra.y == 0.0) { frag_color = blend_color(v_color, v_color.a); return; }
    float half_thickness = thickness * 0.5;
    vec2 st = (frag_position() - bounds.xy) / bounds.w - vec2(0.0, 0.5);
    float frequency = M_PI_F * WAVE_FREQUENCY * thickness / bounds.w;
    float amplitude = (thickness * WAVE_HEIGHT_RATIO) / bounds.w;
    float sine = sin(st.x * frequency) * amplitude;
    float dSine = cos(st.x * frequency) * amplitude * frequency;
    float distance = (st.y - sine) / sqrt(1.0 + dSine * dSine);
    float distance_in_pixels = distance * bounds.w;
    float distance_from_top_border = distance_in_pixels - half_thickness;
    float distance_from_bottom_border = distance_in_pixels + half_thickness;
    float alpha = saturate(0.5 - max(-distance_from_bottom_border, distance_from_top_border));
    frag_color = blend_color(v_color, alpha * v_color.a);
}
#endif
#endif

// ======================================================================================== monochrome sprites
#ifdef MONO
// stride 6: bounds, content_mask, color, tile (x, y, w, h in atlas px), rotation_scale (m00, m01, m10, m11), (tx, ty)
uniform sampler2D u_atlas;
uniform vec2 u_atlas_size;
VARYING vec4 v_clip;
VARYING vec2 v_tile;
flat VARYING vec4 v_color;
#ifdef VERTEX
void main() {
    vec2 unit = unit_vertex();
    int id = gl_InstanceID;
    vec4 bounds = fetch(id, 0);
    vec4 tile = fetch(id, 3);
    vec4 rs = fetch(id, 4);
    vec2 tr = fetch(id, 5).xy;
    // Rust stores rotation_scale row-major: [[m00, m01], [m10, m11]].
    mat2 m = mat2(rs.x, rs.z, rs.y, rs.w);
    vec2 position = unit * bounds.zw + bounds.xy;
    vec2 transformed = m * position + tr;
    gl_Position = to_device_position_impl(transformed);
    v_tile = (tile.xy + unit * tile.zw) / u_atlas_size;
    v_color = hsla_to_rgba(fetch(id, 2));
    v_clip = distance_from_clip_rect_impl(transformed, fetch(id, 1));
}
#else
out vec4 frag_color;
void main() {
    float sample_a = texture(u_atlas, v_tile).r;
    if (any(lessThan(v_clip, vec4(0.0)))) { frag_color = vec4(0.0); return; }
    frag_color = blend_color(v_color, sample_a);
}
#endif
#endif

// ======================================================================================== polychrome sprites
#ifdef POLY
// stride 5: bounds, content_mask, radii, tile, (grayscale, opacity)
uniform sampler2D u_atlas;
uniform vec2 u_atlas_size;
VARYING vec4 v_clip;
VARYING vec2 v_tile;
flat VARYING int v_id;
#ifdef VERTEX
void main() {
    vec2 unit = unit_vertex();
    int id = gl_InstanceID;
    vec4 bounds = fetch(id, 0);
    vec4 tile = fetch(id, 3);
    gl_Position = to_device_position(unit, bounds);
    v_tile = (tile.xy + unit * tile.zw) / u_atlas_size;
    v_id = id;
    v_clip = distance_from_clip_rect(unit, bounds, fetch(id, 1));
}
#else
out vec4 frag_color;
void main() {
    vec4 color = texture(u_atlas, v_tile);
    if (any(lessThan(v_clip, vec4(0.0)))) { frag_color = vec4(0.0); return; }
    vec4 bounds = fetch(v_id, 0);
    vec4 radii = fetch(v_id, 2);
    vec4 extra = fetch(v_id, 4);
    float distance = quad_sdf(frag_position(), bounds, radii);
    if (extra.z != 0.0) {
        color.a = 1.0;
    }
    if (extra.x != 0.0) {
        float g = dot(color.rgb, GRAYSCALE_FACTORS);
        color = vec4(vec3(g), color.a);
    }
    frag_color = blend_color(color, extra.y * saturate(0.5 - distance));
}
#endif
#endif

// ======================================================================================== path tiles
#ifdef PATH_TILE
// Port of gpui's wgpu path_tile shader (paths binned into tiles of monotone quadratic curves, analytic coverage).
// per tile (stride 4): (paint texel, first curve texel, curve count, backdrop), (top left, bottom right),
//                      (reference corner, -, -), (curve box top left, curve box bottom right)
// per paint (7 texels at its own index): bounds, content mask, (tag, color space, angle, even_odd), solid, c0, c1, (p0, p1)
// per curve (3 texels at its own index): (p0, p1), (a, b), (sign, -, -, -)
vec4 fetch_at(int idx) { return texelFetch(u_data, ivec2(idx % u_data_width, idx / u_data_width), 0); }
Bg paint_bg(int paint) {
    vec4 meta = fetch_at(paint + 2);
    vec4 pcts = fetch_at(paint + 6);
    return Bg(meta.x, meta.y, meta.z, fetch_at(paint + 3), fetch_at(paint + 4), fetch_at(paint + 5), pcts.x, pcts.y);
}
flat VARYING int v_id;
flat VARYING vec4 v_solid;
flat VARYING vec4 v_color0;
flat VARYING vec4 v_color1;
#ifdef VERTEX
void main() {
    vec2 unit = unit_vertex();
    int id = gl_InstanceID;
    int paint = int(fetch(id, 0).x + 0.5);
    vec4 corners = fetch(id, 1);
    vec4 mask = fetch_at(paint + 1);
    vec2 mask_top_left = mask.xy;
    vec2 mask_bottom_right = mask.xy + mask.zw;
    vec2 top_left = clamp(corners.xy, mask_top_left, mask_bottom_right);
    vec2 bottom_right = clamp(corners.zw, top_left, mask_bottom_right);
    gl_Position = to_device_position_impl(mix(top_left, bottom_right, unit));
    v_id = id;
    prepare_gradient_color(paint_bg(paint), v_solid, v_color0, v_color1);
}
#else
out vec4 frag_color;

float monotone_quadratic_root(float a, float b, float c, float direction) {
    float discriminant = max(b * b - 4.0 * a * c, 0.0);
    float denominator = b + direction * sqrt(discriminant);
    if (denominator == 0.0) {
        return 0.0;
    }
    return saturate(-2.0 * c / denominator);
}

// Coverage estimate adapted from https://github.com/EricLengyel/Slug (SlugPixelShader.hlsl),
// Copyright (c) 2017 Eric Lengyel, MIT license, by way of gpui's shaders.wgsl.
void add_curve_winding(vec2 p0, vec2 p1, vec2 a, vec2 b, float curve_sign, vec2 center, inout vec2 winding,
    inout vec2 weight) {
    float min_x = min(p0.x, p1.x);
    float max_x = max(p0.x, p1.x);
    if (p0.y <= center.y && center.y < p1.y) {
        if (max_x <= center.x - 0.5) {
            winding.x += curve_sign;
        } else {
            float t = monotone_quadratic_root(a.y, b.y, p0.y - center.y, 1.0);
            float x = (a.x * t + b.x) * t + p0.x;
            float distance = center.x - x;
            winding.x += curve_sign * saturate(distance + 0.5);
            weight.x = max(weight.x, saturate(1.0 - 2.0 * abs(distance)));
        }
    }
    if (min_x <= center.x && center.x < max_x) {
        float direction = p1.x > p0.x ? 1.0 : -1.0;
        if (p1.y <= center.y - 0.5) {
            winding.y -= curve_sign * direction;
        } else if (p0.y < center.y + 0.5) {
            float t = monotone_quadratic_root(a.x, b.x, p0.x - center.x, direction);
            float y = (a.y * t + b.y) * t + p0.y;
            float distance = center.y - y;
            winding.y -= curve_sign * direction * saturate(distance + 0.5);
            weight.y = max(weight.y, saturate(1.0 - 2.0 * abs(distance)));
        }
    }
}

void correct_for_endpoint(vec2 endpoint, float step_, vec2 reference, vec2 center, inout vec2 winding) {
    if (endpoint.x <= reference.x) {
        winding.x -= step_ * (float(endpoint.y <= center.y) - float(endpoint.y <= reference.y));
    }
    if (endpoint.y <= reference.y && endpoint.x <= center.x) {
        winding.y += step_;
    }
}

void main() {
    vec2 center = floor(frag_position()) + 0.5;
    vec4 head = fetch(v_id, 0);
    int paint = int(head.x + 0.5);
    Bg bg = paint_bg(paint);
    vec4 curve_box = fetch(v_id, 3);
    if (bg.tag == 0.0 && (any(lessThan(center, curve_box.xy)) || any(greaterThan(center, curve_box.zw)))) {
        frag_color = blend_color(v_solid, 1.0);
        return;
    }
    int curve_start = int(head.y + 0.5);
    int curve_count = int(head.z + 0.5);
    vec2 reference = fetch(v_id, 2).xy;
    vec2 winding = vec2(head.w);
    vec2 weight = vec2(0.0);
    for (int i = 0; i < curve_count; i++) {
        int c = curve_start + i * 3;
        vec4 ends = fetch_at(c);
        vec2 p0 = ends.xy;
        vec2 p1 = ends.zw;
        if (min(p0.x, p1.x) >= center.x + 0.5) {
            break;
        }
        if (p0.y < center.y + 0.5) {
            vec4 ab = fetch_at(c + 1);
            float curve_sign = fetch_at(c + 2).x;
            add_curve_winding(p0, p1, ab.xy, ab.zw, curve_sign, center, winding, weight);
            correct_for_endpoint(p0, curve_sign, reference, center, winding);
            correct_for_endpoint(p1, -curve_sign, reference, center, winding);
        }
    }
    float coverage = max(abs(dot(winding, weight)) / max(weight.x + weight.y, 1.0 / 65536.0),
        min(abs(winding.x), abs(winding.y)));
    if (fetch_at(paint + 2).w != 0.0) {
        coverage = 1.0 - abs(1.0 - fract(coverage * 0.5) * 2.0);
    } else {
        coverage = saturate(coverage);
    }
    if (coverage == 0.0) {
        frag_color = vec4(0.0);
        return;
    }
    vec4 color = gradient_color(bg, frag_position(), fetch_at(paint), v_solid, v_color0, v_color1);
    frag_color = blend_color(color, coverage);
}
#endif
#endif
