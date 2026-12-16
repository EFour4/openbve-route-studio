# AGENTS.md — openBVE 3D Route & Asset Studio (Rust)

## 1. Core Architecture & Workspace Boundaries
This project is a native 3D WYSIWYG Route, Signaling, and Mesh/Animated Editor for openBVE, structured as a modular Cargo Workspace:
- `crates/bve-core`: Lossless CST/AST route parser & serializer (`.csv` / `.rw`), `$Include` resolver, 1D-to-3D cubic/arc spline integrator (`TrackFollower`), block `Section` graph, `Beacon` & `Signal` domain models.
- `crates/bve-formats`: Readers & lossless/structured writers for openBVE 3D assets (`.csv` MeshBuilder, `.b3d`, Wavefront `.obj`/`.mtl`, and `.animated` assemblies) + legacy encoding (`encoding_rs` for UTF-8/Big5-HKSCS/Shift-JIS) & `Transparent(R,G,B)` color-key alpha processing.
- `crates/bve-mesh-ops`: In-editor geometry operations (vertex/face transform, normal flip, double-sided `AddFace2`, UV offset/scale, primitive creation, and Track-Spline Lofting/Extrusion for curved platforms, walls, and OHL catenary).
- `crates/bve-editor`: GUI & 3D viewport powered by `eframe`/`egui`, `wgpu`, `glam`, and `transform-gizmo-egui`, with CPU BVH ray-picking.

## 2. Non-Negotiable Domain Invariants (CRITICAL)
1. **Coordinate System Handedness**:
   - openBVE uses a **LEFT-HANDED** coordinate system (`+X` Right, `+Y` Up, `+Z` Forward along track; Yaw clockwise looking down, Roll clockwise looking forward).
   - `wgpu` / `glam` rendering uses a **RIGHT-HANDED** system. Convert ONLY at the render/gizmo boundary (`z_render = -z_bve`, reverse triangle winding `[i0, i1, i2] -> [i0, i2, i1]`). All domain structs and saved files MUST remain strictly in native openBVE Left-Handed coordinates.
2. **64-Bit Floating-Point & Camera-Relative Origin (RTE)**:
   - Railway routes exceed 40–60 km. Standard `f32` world coordinates suffer severe vertex & gizmo jitter beyond 10 km.
   - ALL spline integration, track positions, and world placements in `bve-core` MUST use `f64` (`glam::DVec3`, `glam::DMat4`).
   - Convert to `f32` ONLY when uploading per-frame transforms to GPU by subtracting `camera_world_pos: DVec3` first (`rel_pos_f32 = (obj_pos_f64 - cam_pos_f64).as_vec3()`).
3. **Lossless Round-Trip Route Saving**:
   - NEVER destroy comments, `$Include`, `$If/$Else`, or unsupported commands (`Ambient`, `Fog`, `Marker`, etc.) when saving `.csv` routes.
   - Store parsed files as a lossless token/line Concrete Syntax Tree (CST) mapped by `FileId` and `Span`. Modifying a `.Curve`, `.Rail`, `.Beacon`, `.SigF`, or `.FreeObj` updates only its specific CST node in-place or inserts cleanly at the sorted `TrackPos` block.

## 3. Idiomatic Rust Coding Standards
- **Domain Newtypes**: Prohibit raw `f64`/`i32` primitive obsession across APIs. Enforce strong newtypes: `TrackPos(pub f64)`, `RailIndex(pub u32)` with sparse IDs mapped to dense storage (never allocate by maximum ID), `SectionIndex(pub usize)`, `StructureId(pub i32)`, `BeaconType(pub i32)`, `BeaconPayload(pub i32)`.
- **Error Handling**: Zero `.unwrap()` or `.expect()` in `bve-core`, `bve-formats`, and `bve-mesh-ops`. Use `thiserror` with exact file path and line number diagnostics for libraries, and `anyhow::Result` in `bve-editor`.
- **No Premature `unsafe`**: Forbid `unsafe` blocks except where strictly required by `bytemuck` (`#[derive(Pod, Zeroable)]`) for `wgpu` uniform/vertex buffers.
- **Verification Gate**: After EVERY milestone or module edit, run:
  1. `cargo fmt --check`
  2. `cargo clippy --workspace --all-targets -- -D warnings`
  3. `cargo test --workspace`
  Fix all warnings and errors before proceeding to the next milestone.