//! openBVE Milestone 3 editor: 3D viewport, RTE camera, streaming assets,
//! instanced `wgpu` rendering, and CPU BVH picking.

pub mod app;
pub mod assembly;
pub mod asset;
pub mod bvh;
pub mod camera;
pub mod culling;
pub mod geom;
pub mod headless;
pub mod meshdata;
pub mod paths;
pub mod picking;
pub mod procedural;
pub mod renderer;
pub mod scene;

mod browser;
mod locale;
