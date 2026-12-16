//! `bve-editor` CLI entry point.
//!
//! Usage:
//!   bve-editor [--route <route.csv>]
//!   bve-editor --route <route.csv> --headless-check [--width N] [--height N]
//!              [--draw-distance N]

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{anyhow, Context as _};

const USAGE: &str = "\
openBVE 3D Route & Asset Studio — Milestone 4 route editor

USAGE:
  bve-editor [--route <route.csv>]
      Open the GUI. If a route is given it loads immediately; File ▸ Open Route…
      (or the toolbar button) opens a route chooser inside the editor.

  bve-editor --route <route.csv> --headless-check [--width N] [--height N]
             [--draw-distance N]
      Load the route, stream all assets, upload GPU resources, render bounded
      offscreen frames, read them back, build the picking BVH, and exit non-zero
      if any wgpu validation error or correctness gate fails.

OPTIONS:
  --route <path>          Route .csv to open (real MTR East Rail Line route supported).
  --headless-check        Run the offscreen GPU smoke check without a window.
  --width <N>             Offscreen width (default 1280).
  --height <N>            Offscreen height (default 720).
  --draw-distance <metres>  Draw distance for the check (500..15000, default 3000).
  -h, --help              Show this help.

Viewport controls:
  Track-Follow: slider for TrackPos, RailIndex selector, Station Jump dropdown,
                Cab / Chase view toggle.
  Free-Fly:     W A S D move, Q/E down/up, hold right mouse to look, wheel or
                Shift adjusts speed (5 m/s .. 500 m/s).
  Orbit:        Alt+Left drag (or F frame selected) to orbit/frame the picked
                object or marker; wheel zooms.
  Picking:      Left-click in the 3D viewport to pick a placed instance or marker.
  View:         Toolbar layer toggles, procedural rail overlay, grid, and the
                full-route alignment overlay.
";

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("bve-editor: {error:#}");
            ExitCode::from(1)
        }
    }
}

fn run() -> anyhow::Result<ExitCode> {
    let mut args = std::env::args().skip(1);
    let mut route: Option<PathBuf> = None;
    let mut headless = false;
    let mut width = 1280_u32;
    let mut height = 720_u32;
    let mut draw_distance = bve_editor::renderer::DEFAULT_DRAW_DISTANCE_M;
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--route" => {
                let value = args
                    .next()
                    .ok_or_else(|| anyhow!("--route requires a path"))?;
                route = Some(PathBuf::from(value));
            }
            "--headless-check" => headless = true,
            "--width" => {
                let value = args
                    .next()
                    .ok_or_else(|| anyhow!("--width requires a number"))?;
                width = value
                    .parse::<u32>()
                    .with_context(|| format!("invalid --width value '{value}'"))?;
            }
            "--height" => {
                let value = args
                    .next()
                    .ok_or_else(|| anyhow!("--height requires a number"))?;
                height = value
                    .parse::<u32>()
                    .with_context(|| format!("invalid --height value '{value}'"))?;
            }
            "--draw-distance" => {
                let value = args
                    .next()
                    .ok_or_else(|| anyhow!("--draw-distance requires a number"))?;
                draw_distance = value
                    .parse::<f64>()
                    .with_context(|| format!("invalid --draw-distance value '{value}'"))?;
            }
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(ExitCode::SUCCESS);
            }
            other => {
                return Err(anyhow!("unknown argument '{other}'. Use --help for usage."));
            }
        }
    }
    if headless {
        let Some(route) = route else {
            return Err(anyhow!("--headless-check requires --route <path.csv>"));
        };
        println!(
            "Loading {} and running headless wgpu check ({}x{}, draw distance {:.0} m)…",
            route.display(),
            width,
            height,
            draw_distance
        );
        let report =
            bve_editor::headless::run_headless_real_route(&route, width, height, draw_distance)
                .with_context(|| format!("headless check failed for {}", route.display()))?;
        print!("{}", bve_editor::headless::format_report(&report));
        if report.passed() {
            Ok(ExitCode::SUCCESS)
        } else {
            eprintln!(
                "headless check gates failed (validation_error={}, asset_failures={}, skeleton_content={}, frame_content={}, visible_instances={})",
                report.validation_error.is_some(),
                report.asset_failures,
                report.skeleton_pixels.has_content(),
                report.last_pixels.has_content(),
                report.last_frame.visible_instances
            );
            Ok(ExitCode::from(2))
        }
    } else {
        bve_editor::app::run_gui(route)?;
        Ok(ExitCode::SUCCESS)
    }
}
