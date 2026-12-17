// FidelityFX Super Resolution Sample
//
// Copyright (c) 2021 Advanced Micro Devices, Inc. All rights reserved.
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files(the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and / or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions :
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
// THE SOFTWARE.
// WGSL adaptation of AMD FSR 1.0 EASU and RCAS, working in display space.
@group(0) @binding(0) var input_image: texture_2d<f32>;
@group(0) @binding(1) var output_image: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(2) var depth: texture_depth_2d;
@group(0) @binding(3) var<uniform> transform: mat4x4f;
@group(0) @binding(4) var velocities: texture_storage_2d<rg32float, write>;

fn pixel(p:vec2i) -> vec3f {
    return textureLoad(input_image,clamp(p,vec2i(0),vec2i(textureDimensions(input_image))-1),0).rgb;
}
fn edge(a:f32,b:f32,c:f32,d:f32,e:f32) -> vec3f {
    let delta=vec2f(d-b,e-a);
    let grad=max(abs(vec2f(d,e)-c),abs(vec2f(b,a)-c));
    let ratio=min(abs(delta)/max(grad,vec2f(1e-6)),vec2f(1.0));
    return vec3f(delta,dot(ratio,ratio));
}

@compute @workgroup_size(8,8)
fn easu(@builtin(global_invocation_id) id:vec3u) {
    let size=textureDimensions(output_image);
    if any(id.xy>=size) {return;}
    let pos=(vec2f(id.xy)+0.5)*vec2f(textureDimensions(input_image))/vec2f(size)-0.5;
    let p=fract(pos);
    let offsets=array<vec2i,12>(
        vec2i(0,-1),vec2i(1,-1),
        vec2i(-1,0),vec2i(0,0),vec2i(1,0),vec2i(2,0),
        vec2i(-1,1),vec2i(0,1),vec2i(1,1),vec2i(2,1),
        vec2i(0,2),vec2i(1,2));
    var c:array<vec3f,12>;
    var l:array<f32,12>;
    for(var i=0;i<12;i++){
        c[i]=pixel(vec2i(floor(pos))+offsets[i]);
        l[i]=dot(c[i],vec3f(0.5,1.0,0.5));
    }
    let g=mix(mix(edge(l[0],l[2],l[3],l[4],l[7]),edge(l[1],l[3],l[4],l[5],l[8]),p.x),
              mix(edge(l[3],l[6],l[7],l[8],l[10]),edge(l[4],l[7],l[8],l[9],l[11]),p.x),p.y);
    let dir=normalize(select(g.xy,vec2f(1,0),dot(g.xy,g.xy)<1.0/32768.0));
    let strength=g.z*g.z*0.25;
    let stretch=mix(vec2f(1),vec2f(1.0/max(abs(dir.x),abs(dir.y)),0.5),strength);
    let lob=mix(0.5,0.21,strength);
    var sum=vec4f(0);
    for(var i=0;i<12;i++){
        let off=vec2f(offsets[i])-p;
        let v=vec2f(dot(dir,off),dot(vec2f(-dir.y,dir.x),off))*stretch;
        let d=min(dot(v,v),1.0/lob);
        let a=lob*d-1.0;
        let b=0.4*d-1.0;
        sum+=vec4f(c[i],1.0)*(a*a*(1.5625*b*b-0.5625));
    }
    let lo=min(min(c[3],c[4]),min(c[7],c[8]));
    let hi=max(max(c[3],c[4]),max(c[7],c[8]));
    textureStore(output_image,id.xy,vec4f(clamp(sum.xyz/max(sum.w,1e-6),lo,hi),1));
}

@compute @workgroup_size(8,8)
fn rcas(@builtin(global_invocation_id) id:vec3u) {
    if any(id.xy>=textureDimensions(output_image)) {return;}
    let p=vec2i(id.xy);
    let b=pixel(p+vec2i(0,-1));
    let d=pixel(p+vec2i(-1,0));
    let e=pixel(p);
    let f=pixel(p+vec2i(1,0));
    let h=pixel(p+vec2i(0,1));
    let lo=min(min(b,d),min(f,h));
    let hi=max(max(b,d),max(f,h));
    let hit=max(-min(lo,e)/max(4.0*hi,vec3f(1e-6)),(1.0-max(hi,e))/min(4.0*lo-4.0,vec3f(-1e-6)));
    let w=clamp(max(max(hit.r,hit.g),hit.b),-0.1875,0.0)*0.7;
    textureStore(output_image,id.xy,vec4f((e+w*(b+d+f+h))/(1.0+4.0*w),1.0));
}

// Map this pixel to its previous camera location, using reverse depth.
fn reproject(uv:vec2f, at:vec2f) -> vec2f {
    let sz=vec2i(textureDimensions(depth));
    let z=textureLoad(depth,clamp(vec2i(at*vec2f(sz)),vec2i(0),sz-1),0);
    let clip=transform*vec4f(uv*vec2f(2,-2)+vec2f(-1,1),z,1);
    return clip.xy/max(clip.w,1e-5)*vec2f(0.5,-0.5)+0.5;
}
@compute @workgroup_size(8,8)
fn motion(@builtin(global_invocation_id) id:vec3u) {
    if any(id.xy>=textureDimensions(depth)) {return;}
    let size=vec2f(textureDimensions(depth));
    let uv=(vec2f(id.xy)+0.5)/size;
    textureStore(velocities,id.xy,vec4f((reproject(uv,uv)-uv)*size,0,1));
}
// Linear scene inputs for FSR 3.1. Motion is current-to-previous in render pixels.
@group(0) @binding(5) var linear_color: texture_storage_2d<rgba16float, write>;
@group(0) @binding(6) var raw_depth: texture_storage_2d<r32float, write>;
@group(0) @binding(7) var flow: texture_storage_2d<rg16float, write>;
@compute @workgroup_size(8,8)
fn prepare_fsr(@builtin(global_invocation_id) id:vec3u) {
    if any(id.xy>=textureDimensions(depth)) {return;}
    let size=vec2f(textureDimensions(depth));
    let uv=(vec2f(id.xy)+0.5)/size;
    textureStore(linear_color,id.xy,textureLoad(input_image,id.xy,0));
    textureStore(raw_depth,id.xy,vec4f(textureLoad(depth,id.xy,0)));
    textureStore(flow,id.xy,vec4f(clamp((reproject(uv,uv)-uv)*size,vec2f(-32000),vec2f(32000)),0,1));
}

@compute @workgroup_size(8,8)
fn encode_sdr(@builtin(global_invocation_id) id:vec3u) {
    if any(id.xy>=textureDimensions(output_image)) {return;}
    let c=clamp(textureLoad(input_image,id.xy,0).rgb,vec3f(0),vec3f(1));
    let srgb=select(1.055*pow(c,vec3f(1.0/2.4))-0.055,12.92*c,c<=vec3f(0.0031308));
    textureStore(output_image,id.xy,vec4f(srgb,1));
}
