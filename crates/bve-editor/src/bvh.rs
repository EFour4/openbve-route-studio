//! Bounding volume hierarchy (BVH) over native `f64` AABB items.
//!
//! The BVH accelerates CPU picking for the openBVE route editor. Every bound,
//! ray, hit point and distance stays in native openBVE left-handed `f64` world
//! space; nothing here rounds to `f32` or flips an axis. Renderer conversions
//! belong at the GPU boundary only.
//!
//! # Conventions
//!
//! Items are indexed by their position in the slice passed to [`Bvh::build`].
//! Input bounds that fail [`Aabb::is_valid`] (empty, inverted, NaN, or
//! infinite) are skipped: they keep their slot, but never appear in query
//! results and [`Bvh::item_bounds`] returns `None` for them. Zero-volume boxes
//! are valid items.
//!
//! The tree is built top-down with a median split on the longest centroid axis
//! and stores eight items per leaf at most. Build and every traversal are
//! iterative, so the stack depth is bounded by the tree height even for
//! hundreds of thousands of boxes.
//!
//! [`BvhStats::max_depth`] counts edges from the root: an empty tree and a tree
//! consisting of a single leaf both report zero. When [`Bvh::raycast`] finds
//! several items at the same entry distance, the lowest item index wins.
//! [`Bvh::query_aabb`] treats touching boxes as intersecting and returns item
//! indices in ascending order.
//!
//! Both ray queries accept a positive `max_distance`; `f64::INFINITY` means
//! unbounded. Zero, negative, NaN and `-infinity` distances, and non-finite or
//! zero-direction rays, return `None` without touching the tree. A ray whose
//! origin lies inside a box enters that box at `t = 0`.

use glam::DVec3;

use crate::geom::{Aabb, Ray};

/// Maximum number of items stored in one BVH leaf.
const MAX_LEAF_ITEMS: usize = 8;

/// A bounding-box hit returned by [`Bvh::raycast`].
///
/// `t` is the distance along the ray at which the ray enters the item's AABB,
/// not the exact surface distance. [`Bvh::raycast_filtered`] returns exact
/// distances instead.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BvhHit {
    /// Index of the hit item in the slice passed to [`Bvh::build`].
    pub item: usize,
    /// Distance along the ray to the entry point of the item's AABB.
    pub t: f64,
    /// World-space entry point, equal to `ray.point_at(t)`.
    pub point: DVec3,
}

/// Structural counters for a built [`Bvh`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BvhStats {
    /// Number of valid indexed items (input items whose bounds were invalid are
    /// not counted).
    pub items: usize,
    /// Total number of nodes, both internal nodes and leaves.
    pub nodes: usize,
    /// Number of leaves.
    pub leaves: usize,
    /// Maximum leaf depth measured in edges from the root. Zero for an empty
    /// tree and for a tree whose root is a single leaf.
    pub max_depth: usize,
}

/// A single BVH node. Leaves store a range into the BVH's index array; internal
/// nodes store the index of their left child, whose right sibling is allocated
/// immediately after it.
#[derive(Clone, Copy, Debug)]
struct Node {
    bounds: Aabb,
    /// Leaf: index of the first item in `indices`. Internal: left child index.
    first_or_left: u32,
    /// Leaf: number of items (`1..=MAX_LEAF_ITEMS`). Internal: zero.
    count: u32,
}

impl Node {
    const fn placeholder() -> Self {
        Self {
            bounds: Aabb::empty(),
            first_or_left: 0,
            count: 0,
        }
    }
}

/// Work item for the iterative top-down build.
#[derive(Clone, Copy, Debug)]
struct BuildTask {
    node: usize,
    start: usize,
    end: usize,
    depth: usize,
}

/// A refittable bounding volume hierarchy over `Aabb` items.
///
/// Build it once with [`Bvh::build`] and query it as often as needed;
/// [`Bvh::raycast`], [`Bvh::raycast_filtered`] and [`Bvh::query_aabb`] take
/// `&self` and are read-only. See the [module documentation](self) for the
/// coordinate, skipping, ordering and distance conventions.
#[derive(Clone, Debug, Default)]
pub struct Bvh {
    nodes: Vec<Node>,
    /// Original item indices of all valid items, reordered so that every leaf
    /// owns a contiguous range.
    indices: Vec<u32>,
    /// Original input bounds, indexed by original item index. Skipped items
    /// hold [`Aabb::empty`].
    item_bounds: Vec<Aabb>,
    stats: BvhStats,
}

impl Bvh {
    /// Refit moved items bottom-up. Fall back to repartitioning if the set
    /// of valid items changed, for example after an asset finishes loading.
    pub(crate) fn refit(&mut self, bounds: &[Aabb]) {
        if bounds.len() != self.item_bounds.len()
            || self.stats.items != bounds.len()
            || bounds.iter().any(|b| !b.is_valid())
        {
            *self = Self::build(bounds);
            return;
        }
        self.item_bounds.copy_from_slice(bounds);
        for i in (0..self.nodes.len()).rev() {
            let node = self.nodes[i];
            let first = node.first_or_left as usize;
            self.nodes[i].bounds = if node.count == 0 {
                self.nodes[first].bounds.union(self.nodes[first + 1].bounds)
            } else {
                union_item_bounds(bounds, &self.indices[first..first + node.count as usize])
            };
        }
    }

    /// Builds a BVH over all valid bounds in `bounds`.
    ///
    /// Item indices always refer to positions in `bounds`, even when some
    /// bounds are skipped. Invalid or empty bounds are omitted from the tree.
    /// An empty (or all-invalid) slice yields an empty, valid BVH.
    #[must_use]
    pub fn build(bounds: &[Aabb]) -> Self {
        let item_bounds: Vec<Aabb> = bounds
            .iter()
            .map(|bound| {
                if bound.is_valid() {
                    *bound
                } else {
                    Aabb::empty()
                }
            })
            .collect();
        let mut indices: Vec<u32> = Vec::new();
        for (index, bound) in bounds.iter().enumerate() {
            if bound.is_valid() {
                indices.push(index as u32);
            }
        }
        let items = indices.len();
        if items == 0 {
            return Self {
                nodes: Vec::new(),
                indices,
                item_bounds,
                stats: BvhStats::default(),
            };
        }

        let mut nodes: Vec<Node> = Vec::new();
        nodes.push(Node::placeholder());
        let mut stack: Vec<BuildTask> = vec![BuildTask {
            node: 0,
            start: 0,
            end: items,
            depth: 0,
        }];
        let mut leaves = 0usize;
        let mut max_depth = 0usize;

        while let Some(task) = stack.pop() {
            let item_count = task.end - task.start;
            let node_bounds = union_item_bounds(&item_bounds, &indices[task.start..task.end]);
            max_depth = max_depth.max(task.depth);

            if item_count <= MAX_LEAF_ITEMS {
                nodes[task.node] = Node {
                    bounds: node_bounds,
                    first_or_left: task.start as u32,
                    count: item_count as u32,
                };
                leaves += 1;
                continue;
            }

            // Median split on the axis with the widest centroid spread. All
            // centroids are finite, and ties fall back to the item index, so
            // the partition is deterministic and always makes progress.
            let axis = longest_centroid_axis(&item_bounds, &indices[task.start..task.end]);
            let mid = task.start + item_count / 2;
            indices[task.start..task.end].select_nth_unstable_by(mid - task.start, |a, b| {
                let ca = centroid_of(item_bounds[*a as usize]);
                let cb = centroid_of(item_bounds[*b as usize]);
                ca[axis].total_cmp(&cb[axis]).then_with(|| a.cmp(b))
            });

            // Both children are allocated back to back so an internal node
            // only needs to store the left child index.
            let left_index = nodes.len();
            nodes.push(Node::placeholder());
            nodes.push(Node::placeholder());
            nodes[task.node] = Node {
                bounds: node_bounds,
                first_or_left: left_index as u32,
                count: 0,
            };
            stack.push(BuildTask {
                node: left_index + 1,
                start: mid,
                end: task.end,
                depth: task.depth + 1,
            });
            stack.push(BuildTask {
                node: left_index,
                start: task.start,
                end: mid,
                depth: task.depth + 1,
            });
        }

        let stats = BvhStats {
            items,
            nodes: nodes.len(),
            leaves,
            max_depth,
        };
        Self {
            nodes,
            indices,
            item_bounds,
            stats,
        }
    }

    /// Returns whether the BVH indexes no valid items.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.stats.items == 0
    }

    /// Returns the number of valid indexed items.
    #[must_use]
    pub fn len(&self) -> usize {
        self.stats.items
    }

    /// Returns the structural counters captured at build time.
    #[must_use]
    pub fn stats(&self) -> BvhStats {
        self.stats
    }

    /// Returns the original bounds of `item`, or `None` when `item` is out of
    /// range or was skipped because its input bounds were invalid.
    #[must_use]
    pub fn item_bounds(&self, item: usize) -> Option<Aabb> {
        self.item_bounds
            .get(item)
            .copied()
            .filter(|bounds| bounds.is_valid())
    }

    /// Returns the nearest AABB entry along `ray` within `[0, max_distance]`.
    ///
    /// The search is pruned behind the ray origin and cannot report an item
    /// whose AABB lies beyond `max_distance`. When several items share the same
    /// entry distance, the lowest original item index is returned. `t` is the
    /// slab entry distance (zero when the origin is inside the box) and
    /// `point` equals `ray.point_at(t)`.
    ///
    /// Returns `None` when the ray misses every indexed AABB, when the BVH is
    /// empty, or when the ray is non-finite/zero-direction or `max_distance` is
    /// zero, negative, NaN or `-infinity`. `+infinity` is treated as unbounded.
    #[must_use]
    pub fn raycast(&self, ray: &Ray, max_distance: f64) -> Option<BvhHit> {
        if self.nodes.is_empty() || !ray_is_usable(ray) || !max_distance_is_usable(max_distance) {
            return None;
        }
        let t_max = distance_limit(max_distance);
        let root_entry = self.nodes[0]
            .bounds
            .intersects_ray(ray, 0.0, t_max)
            .filter(|entry| entry.is_finite())?;

        let mut best: Option<(usize, f64)> = None;
        let mut stack: Vec<(u32, f64)> = Vec::with_capacity(64);
        stack.push((0, root_entry));
        let mut scratch = [(f64::INFINITY, 0u32); MAX_LEAF_ITEMS];

        while let Some((node_index, node_entry)) = stack.pop() {
            // Equal entries are kept: a lower-index item may tie the current
            // best, so only strictly farther nodes can be discarded.
            if let Some((_, best_t)) = best {
                if node_entry > best_t {
                    continue;
                }
            }
            let node = self.nodes[node_index as usize];
            if node.count > 0 {
                let start = node.first_or_left as usize;
                let end = start + node.count as usize;
                let limit = best.map_or(t_max, |(_, best_t)| best_t);
                let found = sorted_leaf_entries(
                    &self.item_bounds,
                    &self.indices[start..end],
                    ray,
                    limit,
                    &mut scratch,
                );
                for &(item_entry, raw_item) in &scratch[..found] {
                    if let Some((_, best_t)) = best {
                        if item_entry > best_t {
                            break;
                        }
                    }
                    let item = raw_item as usize;
                    let is_better = match best {
                        None => true,
                        Some((best_item, best_t)) => {
                            item_entry < best_t || (item_entry == best_t && item < best_item)
                        }
                    };
                    if is_better {
                        best = Some((item, item_entry));
                    }
                }
            } else {
                let limit = best.map_or(t_max, |(_, best_t)| best_t);
                self.push_children(node, ray, limit, &mut stack);
            }
        }

        best.map(|(item, t)| BvhHit {
            item,
            t,
            point: ray.point_at(t),
        })
    }

    /// Traverses the BVH near-to-far and returns the nearest exact hit reported
    /// by `test`.
    ///
    /// `test(item)` receives only items whose AABB is hit strictly closer than
    /// the best exact hit found so far and within `[0, max_distance]`. It
    /// returns `Some(exact_hit_t)` for a hit or `None` for a miss. An exact hit
    /// is accepted only when it is finite, non-negative and not beyond
    /// `max_distance`; negative, NaN, infinite and out-of-range values are
    /// ignored. No item is tested twice in one query.
    ///
    /// Because the AABB is a lower bound on geometric hits inside it, pruning
    /// items whose AABB entry is not closer than the current best exact hit
    /// cannot discard a closer exact hit. This remains true when an earlier
    /// item reports an exact distance beyond the AABB entry of a later item.
    /// Ties between equal exact distances keep the first item found.
    ///
    /// Returns `None` when no item yields an accepted hit, when the BVH is
    /// empty, or when the ray is non-finite/zero-direction or `max_distance` is
    /// zero, negative, NaN or `-infinity`. `+infinity` is treated as unbounded.
    /// In those rejected cases `test` is not called.
    pub fn raycast_filtered<F>(
        &self,
        ray: &Ray,
        max_distance: f64,
        mut test: F,
    ) -> Option<(usize, f64)>
    where
        F: FnMut(usize) -> Option<f64>,
    {
        if self.nodes.is_empty() || !ray_is_usable(ray) || !max_distance_is_usable(max_distance) {
            return None;
        }
        let t_max = distance_limit(max_distance);
        let root_entry = self.nodes[0]
            .bounds
            .intersects_ray(ray, 0.0, t_max)
            .filter(|entry| entry.is_finite())?;

        let mut best: Option<(usize, f64)> = None;
        let mut stack: Vec<(u32, f64)> = Vec::with_capacity(64);
        stack.push((0, root_entry));
        let mut scratch = [(f64::INFINITY, 0u32); MAX_LEAF_ITEMS];

        while let Some((node_index, node_entry)) = stack.pop() {
            // A node whose entry equals the current best exact hit can only
            // contain items with entry >= best_t, which cannot improve it.
            if let Some((_, best_t)) = best {
                if node_entry >= best_t {
                    continue;
                }
            }
            let node = self.nodes[node_index as usize];
            if node.count > 0 {
                let start = node.first_or_left as usize;
                let end = start + node.count as usize;
                let limit = best.map_or(t_max, |(_, best_t)| best_t);
                let found = sorted_leaf_entries(
                    &self.item_bounds,
                    &self.indices[start..end],
                    ray,
                    limit,
                    &mut scratch,
                );
                for &(item_entry, raw_item) in &scratch[..found] {
                    if let Some((_, best_t)) = best {
                        if item_entry >= best_t {
                            break;
                        }
                    }
                    let item = raw_item as usize;
                    let Some(hit_t) = test(item) else {
                        continue;
                    };
                    let within_budget = hit_t.is_finite() && (0.0..=max_distance).contains(&hit_t);
                    if within_budget && best.is_none_or(|(_, best_t)| hit_t < best_t) {
                        best = Some((item, hit_t));
                    }
                }
            } else {
                let limit = best.map_or(t_max, |(_, best_t)| best_t);
                self.push_children(node, ray, limit, &mut stack);
            }
        }

        best
    }

    /// Clears `out` and appends every valid item whose AABB intersects `query`.
    ///
    /// The test uses closed intervals on all three axes, so boxes that merely
    /// touch (face, edge or corner) count as intersecting. Results are returned
    /// in ascending original item index order. Invalid queries (empty, inverted,
    /// NaN or infinite bounds) and an empty BVH produce no items; `out` is
    /// cleared in every case.
    pub fn query_aabb(&self, query: &Aabb, out: &mut Vec<usize>) {
        out.clear();
        if self.nodes.is_empty() || !query.is_valid() {
            return;
        }
        if !aabb_intersects(self.nodes[0].bounds, *query) {
            return;
        }

        let mut stack: Vec<u32> = Vec::with_capacity(64);
        stack.push(0);
        while let Some(node_index) = stack.pop() {
            let node = self.nodes[node_index as usize];
            if node.count > 0 {
                let start = node.first_or_left as usize;
                let end = start + node.count as usize;
                for &raw_item in &self.indices[start..end] {
                    let item = raw_item as usize;
                    if aabb_intersects(self.item_bounds[item], *query) {
                        out.push(item);
                    }
                }
            } else {
                let left = node.first_or_left as usize;
                let right = left + 1;
                if aabb_intersects(self.nodes[left].bounds, *query) {
                    stack.push(left as u32);
                }
                if aabb_intersects(self.nodes[right].bounds, *query) {
                    stack.push(right as u32);
                }
            }
        }
        out.sort_unstable();
    }

    /// Checks the structural invariants of the tree.
    ///
    /// This verifies the stats counters, that every node is reachable exactly
    /// once, that internal nodes have two consecutively allocated children and
    /// that their bounds equal the union of those children, that leaves hold
    /// `1..=MAX_LEAF_ITEMS` items, that leaf ranges partition the item index
    /// array, that every valid input item is indexed exactly once, and that
    /// `max_depth` matches the deepest leaf. It never mutates the tree and is
    /// intended for tests and debug assertions.
    ///
    /// # Errors
    ///
    /// Returns a description of the first violated invariant.
    pub fn validate(&self) -> Result<(), String> {
        let indexed = self.indices.len();
        if self.stats.items != indexed {
            return Err(format!(
                "stats.items is {} but {indexed} item indices are stored",
                self.stats.items
            ));
        }
        let valid_bounds = self
            .item_bounds
            .iter()
            .filter(|bounds| bounds.is_valid())
            .count();
        if valid_bounds != indexed {
            return Err(format!(
                "{valid_bounds} valid item bounds exist but {indexed} items are indexed"
            ));
        }
        if indexed == 0 {
            if !self.nodes.is_empty() {
                return Err(format!("empty BVH has {} nodes", self.nodes.len()));
            }
            if self.stats.nodes != 0 || self.stats.leaves != 0 || self.stats.max_depth != 0 {
                return Err("empty BVH has non-zero node, leaf or depth stats".to_string());
            }
            return Ok(());
        }
        if self.nodes.is_empty() {
            return Err("non-empty BVH has no nodes".to_string());
        }
        if self.stats.nodes != self.nodes.len() {
            return Err(format!(
                "stats.nodes is {} but {} nodes are stored",
                self.stats.nodes,
                self.nodes.len()
            ));
        }

        let mut item_seen = vec![false; self.item_bounds.len()];
        let mut node_seen = vec![false; self.nodes.len()];
        let mut leaf_ranges: Vec<(usize, usize)> = Vec::new();
        let mut leaf_count = 0usize;
        let mut max_depth = 0usize;
        let mut stack: Vec<(usize, usize)> = vec![(0, 0)];

        while let Some((node_index, depth)) = stack.pop() {
            if node_index >= self.nodes.len() {
                return Err(format!("node index {node_index} is out of range"));
            }
            if node_seen[node_index] {
                return Err(format!("node {node_index} is reachable more than once"));
            }
            node_seen[node_index] = true;
            let node = self.nodes[node_index];

            if node.count == 0 {
                let left = node.first_or_left as usize;
                if left <= node_index {
                    return Err(format!(
                        "internal node {node_index} has child {left} that is not allocated after it"
                    ));
                }
                let Some(right) = left.checked_add(1) else {
                    return Err(format!("internal node {node_index} child index overflows"));
                };
                if right >= self.nodes.len() {
                    return Err(format!(
                        "internal node {node_index} references missing children {left} and {right}"
                    ));
                }
                let expected = self.nodes[left].bounds.union(self.nodes[right].bounds);
                if expected.min != node.bounds.min || expected.max != node.bounds.max {
                    return Err(format!(
                        "internal node {node_index} bounds do not equal the union of its children"
                    ));
                }
                stack.push((right, depth + 1));
                stack.push((left, depth + 1));
            } else {
                let count = node.count as usize;
                if count > MAX_LEAF_ITEMS {
                    return Err(format!(
                        "leaf node {node_index} stores {count} items (maximum {MAX_LEAF_ITEMS})"
                    ));
                }
                let start = node.first_or_left as usize;
                let Some(end) = start.checked_add(count) else {
                    return Err(format!("leaf node {node_index} item range overflows"));
                };
                if end > self.indices.len() {
                    return Err(format!(
                        "leaf node {node_index} item range {start}..{end} exceeds {} stored indices",
                        self.indices.len()
                    ));
                }
                let mut union = Aabb::empty();
                for &raw_item in &self.indices[start..end] {
                    let item = raw_item as usize;
                    let Some(&bounds) = self.item_bounds.get(item) else {
                        return Err(format!(
                            "leaf node {node_index} references item {item} outside item_bounds"
                        ));
                    };
                    if !bounds.is_valid() {
                        return Err(format!(
                            "leaf node {node_index} references skipped or invalid item {item}"
                        ));
                    }
                    if item_seen[item] {
                        return Err(format!("item {item} is indexed more than once"));
                    }
                    item_seen[item] = true;
                    union = union.union(bounds);
                }
                if union.min != node.bounds.min || union.max != node.bounds.max {
                    return Err(format!(
                        "leaf node {node_index} bounds do not equal the union of its items"
                    ));
                }
                leaf_ranges.push((start, end));
                leaf_count += 1;
                max_depth = max_depth.max(depth);
            }
        }

        if let Some(unvisited) = node_seen.iter().position(|seen| !seen) {
            return Err(format!("node {unvisited} is not reachable from the root"));
        }
        if let Some(missing) = self
            .item_bounds
            .iter()
            .zip(item_seen.iter())
            .position(|(bounds, seen)| bounds.is_valid() && !seen)
        {
            return Err(format!("valid item {missing} is not indexed by any leaf"));
        }

        leaf_ranges.sort_unstable();
        let mut cursor = 0usize;
        for (start, end) in leaf_ranges {
            if start != cursor {
                return Err(format!(
                    "leaf item ranges are not contiguous at index {cursor} (found start {start})"
                ));
            }
            cursor = end;
        }
        if cursor != self.indices.len() {
            return Err(format!(
                "leaf item ranges cover {cursor} of {} stored indices",
                self.indices.len()
            ));
        }
        if self.stats.leaves != leaf_count {
            return Err(format!(
                "stats.leaves is {} but {leaf_count} leaves were found",
                self.stats.leaves
            ));
        }
        if self.stats.max_depth != max_depth {
            return Err(format!(
                "stats.max_depth is {} but the deepest leaf is at depth {max_depth}",
                self.stats.max_depth
            ));
        }
        if self.nodes.len() != 2 * leaf_count - 1 {
            return Err(format!(
                "{} nodes for {leaf_count} leaves violates the full binary tree invariant",
                self.nodes.len()
            ));
        }
        Ok(())
    }

    /// Pushes the children of `node` on `stack` so that the nearer child is
    /// popped and processed first. Child AABBs are clipped to `t_max`.
    fn push_children(&self, node: Node, ray: &Ray, t_max: f64, stack: &mut Vec<(u32, f64)>) {
        let left_raw = node.first_or_left;
        let right_raw = left_raw + 1;
        let left_entry = self.nodes[left_raw as usize]
            .bounds
            .intersects_ray(ray, 0.0, t_max)
            .filter(|entry| entry.is_finite());
        let right_entry = self.nodes[right_raw as usize]
            .bounds
            .intersects_ray(ray, 0.0, t_max)
            .filter(|entry| entry.is_finite());
        match (left_entry, right_entry) {
            (Some(left), Some(right)) => {
                if left <= right {
                    stack.push((right_raw, right));
                    stack.push((left_raw, left));
                } else {
                    stack.push((left_raw, left));
                    stack.push((right_raw, right));
                }
            }
            (Some(left), None) => stack.push((left_raw, left)),
            (None, Some(right)) => stack.push((right_raw, right)),
            (None, None) => {}
        }
    }
}

/// A ray is usable when its origin and direction are finite and its direction
/// has a non-zero squared length (underflow to zero counts as zero).
fn ray_is_usable(ray: &Ray) -> bool {
    ray.origin.is_finite() && ray.direction.is_finite() && ray.direction.length_squared() > 0.0
}

/// Distance limits must be positive. `+infinity` means unbounded, while zero,
/// negative values, NaN and `-infinity` are rejected.
fn max_distance_is_usable(max_distance: f64) -> bool {
    max_distance > 0.0
}

/// Converts an accepted distance limit into the finite `t_max` passed to the
/// slab test. `+infinity` (the only infinite value accepted by
/// [`max_distance_is_usable`]) is treated as unbounded.
fn distance_limit(max_distance: f64) -> f64 {
    if max_distance == f64::INFINITY {
        f64::MAX
    } else {
        max_distance
    }
}

/// Centroid of a valid box, computed without overflowing `min + max`.
fn centroid_of(bounds: Aabb) -> DVec3 {
    bounds.min * 0.5 + bounds.max * 0.5
}

/// Returns the axis (0, 1 or 2) with the widest centroid spread over `items`.
fn longest_centroid_axis(item_bounds: &[Aabb], items: &[u32]) -> usize {
    let mut min = DVec3::splat(f64::INFINITY);
    let mut max = DVec3::splat(f64::NEG_INFINITY);
    for &item in items {
        let centroid = centroid_of(item_bounds[item as usize]);
        min = min.min(centroid);
        max = max.max(centroid);
    }
    let extent = max - min;
    if extent.x >= extent.y && extent.x >= extent.z {
        0
    } else if extent.y >= extent.z {
        1
    } else {
        2
    }
}

/// Tight union of the bounds of `items` in the original `item_bounds` array.
fn union_item_bounds(item_bounds: &[Aabb], items: &[u32]) -> Aabb {
    let mut union = Aabb::empty();
    for &item in items {
        union = union.union(item_bounds[item as usize]);
    }
    union
}

/// Collects the leaf items whose AABB entry lies within `[0, t_max]` and sorts
/// them near-to-far by entry distance, then by item index. Returns the number
/// of scratch slots filled.
fn sorted_leaf_entries(
    item_bounds: &[Aabb],
    leaf_items: &[u32],
    ray: &Ray,
    t_max: f64,
    scratch: &mut [(f64, u32); MAX_LEAF_ITEMS],
) -> usize {
    debug_assert!(leaf_items.len() <= MAX_LEAF_ITEMS);
    let mut len = 0usize;
    for &item in leaf_items {
        let Some(entry) = item_bounds[item as usize].intersects_ray(ray, 0.0, t_max) else {
            continue;
        };
        if !entry.is_finite() {
            continue;
        }
        if let Some(slot) = scratch.get_mut(len) {
            *slot = (entry, item);
            len += 1;
        }
    }
    scratch[..len].sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    len
}

/// Closed-interval AABB overlap: touching faces, edges and corners count.
fn aabb_intersects(a: Aabb, b: Aabb) -> bool {
    a.min.cmple(b.max).all() && a.max.cmpge(b.min).all()
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use glam::DVec3;

    use super::{Bvh, BvhHit, BvhStats, MAX_LEAF_ITEMS};
    use crate::geom::{Aabb, Ray};

    /// Small deterministic linear congruential generator for reproducible
    /// random tests. No external `rand` crate is used.
    struct Lcg {
        state: u64,
    }

    impl Lcg {
        fn new(seed: u64) -> Self {
            Self { state: seed }
        }

        fn next_u32(&mut self) -> u32 {
            self.state = self
                .state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.state >> 32) as u32
        }

        /// Uniform value in `[0, 1)` built from the top 53 bits.
        fn unit(&mut self) -> f64 {
            let high = u64::from(self.next_u32());
            let low = u64::from(self.next_u32());
            let value = (high << 32) | low;
            (value >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0)
        }

        fn range(&mut self, low: f64, high: f64) -> f64 {
            low + (high - low) * self.unit()
        }

        fn below(&mut self, bound: u32) -> u32 {
            self.next_u32() % bound
        }
    }

    fn make_ray(origin: DVec3, direction: DVec3) -> Ray {
        match Ray::new(origin, direction) {
            Some(ray) => ray,
            None => panic!("test constructed an invalid ray"),
        }
    }

    fn random_boxes(count: usize, seed: u64) -> Vec<Aabb> {
        let mut rng = Lcg::new(seed);
        (0..count)
            .map(|_| {
                let center = DVec3::new(
                    rng.range(-90.0, 90.0),
                    rng.range(-12.0, 12.0),
                    rng.range(-90.0, 90.0),
                );
                let half = DVec3::new(
                    rng.range(0.15, 2.5),
                    rng.range(0.15, 2.5),
                    rng.range(0.15, 2.5),
                );
                Aabb::from_center_half(center, half)
            })
            .collect()
    }

    fn random_ray(rng: &mut Lcg) -> Ray {
        let origin = DVec3::new(
            rng.range(-120.0, 120.0),
            rng.range(-25.0, 25.0),
            rng.range(-120.0, 120.0),
        );
        let target = DVec3::new(
            rng.range(-90.0, 90.0),
            rng.range(-12.0, 12.0),
            rng.range(-90.0, 90.0),
        );
        make_ray(origin, target - origin)
    }

    /// Independent brute-force nearest AABB entry. Ties keep the lowest index,
    /// matching the documented `raycast` tie-break.
    fn brute_raycast(bounds: &[Aabb], ray: &Ray, max_distance: f64) -> Option<(usize, f64)> {
        let mut best: Option<(usize, f64)> = None;
        for (item, bound) in bounds.iter().enumerate() {
            let Some(entry) = bound.intersects_ray(ray, 0.0, max_distance) else {
                continue;
            };
            if best.is_none_or(|(_, best_t)| entry < best_t) {
                best = Some((item, entry));
            }
        }
        best
    }

    fn aabb_overlaps(a: Aabb, b: Aabb) -> bool {
        a.min.x <= b.max.x
            && a.max.x >= b.min.x
            && a.min.y <= b.max.y
            && a.max.y >= b.min.y
            && a.min.z <= b.max.z
            && a.max.z >= b.min.z
    }

    fn brute_query_aabb(bounds: &[Aabb], query: &Aabb) -> Vec<usize> {
        if !query.is_valid() {
            return Vec::new();
        }
        let mut result = Vec::new();
        for (item, bound) in bounds.iter().enumerate() {
            if bound.is_valid() && aabb_overlaps(*bound, *query) {
                result.push(item);
            }
        }
        result
    }

    /// A sphere strictly inside the AABB, so its exact entry distance is never
    /// smaller than the AABB entry distance. This makes it a valid "exact"
    /// test closure for `raycast_filtered`.
    fn sphere_for(bound: Aabb) -> (DVec3, f64) {
        let center = bound.center();
        let half = bound.half_extents();
        let radius = half.x.min(half.y).min(half.z) * 0.6;
        (center, radius)
    }

    /// First non-negative intersection distance of `ray` with a sphere.
    fn ray_sphere_entry(ray: &Ray, center: DVec3, radius: f64) -> Option<f64> {
        let offset = ray.origin - center;
        let a = ray.direction.length_squared();
        let b = offset.dot(ray.direction);
        let c = offset.length_squared() - radius * radius;
        let discriminant = b * b - a * c;
        if discriminant < 0.0 || a <= 0.0 {
            return None;
        }
        let root = discriminant.sqrt();
        let entry = (-b - root) / a;
        let exit = (-b + root) / a;
        if entry >= 0.0 {
            Some(entry)
        } else if exit >= 0.0 {
            Some(exit)
        } else {
            None
        }
    }

    /// Brute-force nearest sphere hit within `max_distance`, checked over every
    /// valid item (not only those whose AABB entry is still a candidate).
    fn brute_sphere_filtered(
        bounds: &[Aabb],
        ray: &Ray,
        max_distance: f64,
    ) -> Option<(usize, f64)> {
        let mut best: Option<(usize, f64)> = None;
        for (item, bound) in bounds.iter().enumerate() {
            if !bound.is_valid() {
                continue;
            }
            let (center, radius) = sphere_for(*bound);
            let Some(hit) = ray_sphere_entry(ray, center, radius) else {
                continue;
            };
            if hit.is_finite()
                && (0.0..=max_distance).contains(&hit)
                && best.is_none_or(|(_, best_t)| hit < best_t)
            {
                best = Some((item, hit));
            }
        }
        best
    }

    #[test]
    fn empty_and_all_invalid_builds_are_empty() {
        let empty = Bvh::build(&[]);
        assert!(empty.is_empty());
        assert_eq!(empty.len(), 0);
        assert_eq!(empty.stats(), BvhStats::default());
        assert!(empty.validate().is_ok());
        assert_eq!(empty.item_bounds(0), None);

        let ray = make_ray(DVec3::ZERO, DVec3::Z);
        assert!(empty.raycast(&ray, 100.0).is_none());
        assert!(empty.raycast_filtered(&ray, 100.0, |_| Some(0.5)).is_none());
        let mut out = vec![4, 5];
        empty.query_aabb(
            &Aabb::from_corners(DVec3::splat(-1.0), DVec3::ONE),
            &mut out,
        );
        assert!(out.is_empty());

        let invalid = vec![
            Aabb::empty(),
            Aabb {
                min: DVec3::ONE,
                max: DVec3::ZERO,
            },
            Aabb {
                min: DVec3::new(f64::NAN, 0.0, 0.0),
                max: DVec3::ONE,
            },
            Aabb {
                min: DVec3::ZERO,
                max: DVec3::new(1.0, f64::INFINITY, 1.0),
            },
            Aabb {
                min: DVec3::new(f64::NEG_INFINITY, 0.0, 0.0),
                max: DVec3::ONE,
            },
        ];
        let skipped = Bvh::build(&invalid);
        assert!(skipped.is_empty());
        assert_eq!(skipped.len(), 0);
        assert_eq!(skipped.stats(), BvhStats::default());
        assert!(skipped.validate().is_ok());
        for item in 0..invalid.len() {
            assert_eq!(skipped.item_bounds(item), None, "skipped item {item}");
        }
        assert_eq!(skipped.item_bounds(invalid.len()), None);
        assert!(skipped.raycast(&ray, 100.0).is_none());
        let mut calls = 0usize;
        assert!(skipped
            .raycast_filtered(&ray, 100.0, |_| {
                calls += 1;
                Some(1.0)
            })
            .is_none());
        assert_eq!(calls, 0);
        skipped.query_aabb(
            &Aabb::from_corners(DVec3::splat(-1.0), DVec3::ONE),
            &mut out,
        );
        assert!(out.is_empty());

        // A default-constructed BVH also behaves like an empty build.
        let default = Bvh::default();
        assert!(default.is_empty());
        assert_eq!(default.len(), 0);
        assert_eq!(default.stats(), BvhStats::default());
        assert!(default.validate().is_ok());
    }

    #[test]
    fn single_box_raycast_stats_and_bounds() {
        let bound = Aabb::from_corners(DVec3::new(-1.0, -2.0, 3.0), DVec3::new(1.0, 2.0, 5.0));
        let bvh = Bvh::build(&[bound]);
        assert!(!bvh.is_empty());
        assert_eq!(bvh.len(), 1);
        assert_eq!(
            bvh.stats(),
            BvhStats {
                items: 1,
                nodes: 1,
                leaves: 1,
                max_depth: 0,
            }
        );
        assert_eq!(bvh.item_bounds(0), Some(bound));
        assert_eq!(bvh.item_bounds(1), None);
        assert!(bvh.validate().is_ok());

        let ray = make_ray(DVec3::ZERO, DVec3::Z);
        let hit = bvh.raycast(&ray, 100.0);
        let Some(hit) = hit else {
            panic!("expected a hit");
        };
        assert_eq!(hit.item, 0);
        assert!((hit.t - 3.0).abs() <= 1e-12);
        assert_eq!(hit.point, DVec3::new(0.0, 0.0, 3.0));
        assert_eq!(
            bvh.raycast_filtered(&ray, 100.0, |item| (item == 0).then_some(4.25)),
            Some((0, 4.25))
        );
        assert_eq!(bvh.raycast_filtered(&ray, 100.0, |_| None), None);
        assert!(bvh.raycast(&ray, 2.5).is_none());
        assert!(bvh.raycast(&ray, 3.0).is_some());
        // +infinity means unbounded, including for exact-hit budgets.
        assert_eq!(bvh.raycast(&ray, f64::INFINITY), Some(hit));
        assert_eq!(
            bvh.raycast_filtered(&ray, f64::INFINITY, |_| Some(1.0e12)),
            Some((0, 1.0e12))
        );
        assert_eq!(
            bvh.raycast_filtered(&ray, f64::INFINITY, |_| Some(f64::INFINITY)),
            None
        );

        let miss = make_ray(DVec3::new(3.0, 0.0, 0.0), DVec3::Z);
        assert!(bvh.raycast(&miss, 100.0).is_none());
        let behind = make_ray(DVec3::new(0.0, 0.0, 8.0), DVec3::Z);
        assert!(bvh.raycast(&behind, 100.0).is_none());
        assert!(bvh
            .raycast_filtered(&behind, 100.0, |_| panic!("behind ray must not be tested"))
            .is_none());

        let mut out = vec![99];
        bvh.query_aabb(
            &Aabb::from_corners(DVec3::new(0.0, 0.0, 4.0), DVec3::new(0.0, 0.0, 4.0)),
            &mut out,
        );
        assert_eq!(out, vec![0]);
        bvh.query_aabb(&Aabb::empty(), &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn two_boxes_returns_nearest_and_breaks_entry_ties_by_index() {
        let near = Aabb::from_corners(DVec3::new(-1.0, -1.0, 5.0), DVec3::new(1.0, 1.0, 6.0));
        let far = Aabb::from_corners(DVec3::new(-1.0, -1.0, 10.0), DVec3::new(1.0, 1.0, 11.0));
        let ray = make_ray(DVec3::ZERO, DVec3::Z);

        // The nearer box is last in input order: original item indices survive.
        let bvh = Bvh::build(&[far, near]);
        assert_eq!(
            bvh.raycast(&ray, 100.0),
            Some(BvhHit {
                item: 1,
                t: 5.0,
                point: DVec3::new(0.0, 0.0, 5.0),
            })
        );
        assert_eq!(
            bvh.raycast_filtered(&ray, 100.0, |item| Some(50.0 - item as f64)),
            Some((1, 49.0))
        );
        assert!(bvh.validate().is_ok());

        // Identical entry distances: the lowest original item index wins, like
        // the brute-force reference scan.
        let a = Aabb::from_corners(DVec3::new(-1.0, -1.0, 5.0), DVec3::new(1.0, 1.0, 6.0));
        let b = Aabb::from_corners(DVec3::new(-2.0, -2.0, 5.0), DVec3::new(2.0, 2.0, 8.0));
        for bounds in [vec![a, b], vec![b, a]] {
            let bvh = Bvh::build(&bounds);
            let hit = bvh.raycast(&ray, 100.0);
            let Some(hit) = hit else {
                panic!("expected a tie hit");
            };
            assert_eq!(hit.t, 5.0);
            assert_eq!(hit.item, 0);
            assert_eq!(
                bvh.raycast_filtered(&ray, 100.0, |item| Some(6.0 + item as f64)),
                Some((0, 6.0))
            );
        }
    }

    #[test]
    fn identical_boxes_build_balanced_and_break_ties_by_index() {
        let identical = Aabb::from_corners(DVec3::new(-1.0, -1.0, 5.0), DVec3::new(1.0, 1.0, 6.0));
        let bounds = vec![identical; 100];
        let bvh = Bvh::build(&bounds);
        let stats = bvh.stats();
        assert_eq!(stats.items, 100);
        assert_eq!(stats.nodes, stats.leaves * 2 - 1);
        // Every centroid is equal, so the median split falls back to the item
        // index and still halves the range: 100 -> 50 -> 25 -> 13/12 -> leaves.
        assert_eq!(stats.max_depth, 4);
        assert!(bvh.validate().is_ok());

        let ray = make_ray(DVec3::ZERO, DVec3::Z);
        let hit = bvh.raycast(&ray, 100.0);
        let Some(hit) = hit else {
            panic!("expected an identical-box hit");
        };
        assert_eq!(hit.item, 0);
        assert_eq!(hit.t, 5.0);
        let mut out = vec![999];
        bvh.query_aabb(&identical, &mut out);
        assert_eq!(out, (0..100).collect::<Vec<_>>());
    }

    #[test]
    fn balanced_tree_stats_and_item_bounds() {
        let mut rng = Lcg::new(0xBEEF_1234);
        let bounds: Vec<Aabb> = (0..257)
            .map(|_| {
                let center = DVec3::new(
                    rng.range(-100.0, 100.0),
                    rng.range(-5.0, 5.0),
                    rng.range(-100.0, 100.0),
                );
                let half = DVec3::new(
                    rng.range(0.1, 2.0),
                    rng.range(0.1, 2.0),
                    rng.range(0.1, 2.0),
                );
                Aabb::from_center_half(center, half)
            })
            .collect();
        let bvh = Bvh::build(&bounds);
        let stats = bvh.stats();
        assert_eq!(stats.items, 257);
        assert_eq!(bvh.len(), 257);
        assert_eq!(stats.nodes, stats.leaves * 2 - 1);
        assert_eq!(stats.nodes % 2, 1);
        assert!(stats.leaves >= stats.items.div_ceil(MAX_LEAF_ITEMS));
        assert!(stats.leaves <= stats.items);
        // 257 items split at the median until each leaf holds at most 8 items:
        // 257 -> 129 -> 65 -> 33 -> 17 -> 9 -> 5, so the deepest leaf is at 6.
        assert_eq!(stats.max_depth, 6);
        assert!(bvh.validate().is_ok());

        for (item, bound) in bounds.iter().enumerate() {
            assert_eq!(bvh.item_bounds(item), Some(*bound), "item {item}");
        }
        assert_eq!(bvh.item_bounds(bounds.len()), None);

        let all = Aabb::from_corners(DVec3::splat(-200.0), DVec3::splat(200.0));
        let mut out = Vec::new();
        bvh.query_aabb(&all, &mut out);
        assert_eq!(out, (0..bounds.len()).collect::<Vec<_>>());
    }

    #[test]
    fn small_item_counts_build_and_validate() {
        for count in 0..=65usize {
            let bounds: Vec<Aabb> = (0..count)
                .map(|index| {
                    let z = index as f64 * 2.0;
                    Aabb::from_corners(DVec3::new(-1.0, -1.0, z), DVec3::new(1.0, 1.0, z + 1.0))
                })
                .collect();
            let bvh = Bvh::build(&bounds);
            let stats = bvh.stats();
            assert_eq!(stats.items, count, "count {count}");
            assert!(bvh.validate().is_ok(), "count {count}");
            if count == 0 {
                assert!(bvh.is_empty());
                continue;
            }
            assert_eq!(stats.nodes, stats.leaves * 2 - 1, "count {count}");
            assert!(
                stats.leaves >= count.div_ceil(MAX_LEAF_ITEMS),
                "count {count}"
            );
            assert!(stats.leaves <= count, "count {count}");
            assert!(stats.max_depth <= count, "count {count}");

            let ray = make_ray(DVec3::new(0.0, 0.0, -5.0), DVec3::Z);
            let hit = bvh.raycast(&ray, 1_000.0);
            let Some(hit) = hit else {
                panic!("count {count}: expected a hit");
            };
            assert_eq!(hit.item, 0, "count {count}: nearest is the first box");
            assert_eq!(hit.t, 5.0, "count {count}");

            let mut out = vec![usize::MAX];
            let all = Aabb::from_corners(
                DVec3::new(-2.0, -2.0, -1.0),
                DVec3::new(2.0, 2.0, 2.0 * count as f64),
            );
            bvh.query_aabb(&all, &mut out);
            assert_eq!(out, (0..count).collect::<Vec<_>>(), "count {count}");
        }
    }

    #[test]
    fn mixed_empty_aabbs_are_skipped_and_original_indices_are_preserved() {
        let box0 = Aabb::from_corners(DVec3::new(0.0, 0.0, 10.0), DVec3::new(1.0, 1.0, 11.0));
        let box5 = Aabb::from_corners(DVec3::new(0.0, 0.0, 20.0), DVec3::new(1.0, 1.0, 21.0));
        let point = Aabb::from_corners(DVec3::new(0.0, 0.0, 30.0), DVec3::new(0.0, 0.0, 30.0));
        let box8 = Aabb::from_corners(DVec3::new(0.0, 0.0, 40.0), DVec3::new(1.0, 1.0, 41.0));
        let bounds = vec![
            box0,
            Aabb::empty(),
            Aabb {
                min: DVec3::splat(5.0),
                max: DVec3::splat(4.0),
            },
            Aabb {
                min: DVec3::new(f64::NAN, 0.0, 0.0),
                max: DVec3::new(1.0, 1.0, 1.0),
            },
            Aabb {
                min: DVec3::splat(f64::NEG_INFINITY),
                max: DVec3::splat(f64::INFINITY),
            },
            box5,
            point,
            Aabb {
                min: DVec3::new(1.0, 0.0, 0.0),
                max: DVec3::new(0.0, 1.0, 1.0),
            },
            box8,
        ];
        let bvh = Bvh::build(&bounds);
        let stats = bvh.stats();
        assert_eq!(stats.items, 4);
        assert_eq!(bvh.len(), 4);
        assert_eq!(stats.leaves, 1);
        assert_eq!(stats.nodes, 1);
        assert_eq!(stats.max_depth, 0);
        assert!(bvh.validate().is_ok());

        let expected_bounds = [
            (0usize, Some(box0)),
            (1, None),
            (2, None),
            (3, None),
            (4, None),
            (5, Some(box5)),
            (6, Some(point)),
            (7, None),
            (8, Some(box8)),
        ];
        for (item, expected) in expected_bounds {
            assert_eq!(bvh.item_bounds(item), expected, "item_bounds({item})");
        }
        assert_eq!(bvh.item_bounds(9), None);

        let ray = make_ray(DVec3::new(0.5, 0.5, -5.0), DVec3::Z);
        assert_eq!(
            bvh.raycast(&ray, 100.0),
            Some(BvhHit {
                item: 0,
                t: 15.0,
                point: DVec3::new(0.5, 0.5, 10.0),
            })
        );
        let mut tested = Vec::new();
        let filtered = bvh.raycast_filtered(&ray, 100.0, |item| {
            tested.push(item);
            let bound = bvh.item_bounds(item)?;
            // Exact hit 0.25 m into each box's z range.
            Some(bound.min.z + 0.25 - ray.origin.z)
        });
        assert_eq!(filtered, Some((0, 15.25)));
        assert_eq!(
            tested,
            vec![0],
            "later items must be pruned once original index 0 reports 15.25"
        );

        // The point box at original item index 6 is nearest to this ray; the
        // earlier boxes lie behind the origin.
        let point_ray = make_ray(DVec3::new(0.0, 0.0, 29.5), DVec3::Z);
        assert_eq!(
            bvh.raycast(&point_ray, 100.0),
            Some(BvhHit {
                item: 6,
                t: 0.5,
                point: DVec3::new(0.0, 0.0, 30.0),
            })
        );
        assert_eq!(
            bvh.raycast_filtered(&point_ray, 100.0, |item| { (item == 6).then_some(0.25) }),
            Some((6, 0.25))
        );

        let mut out = vec![100, 200];
        bvh.query_aabb(
            &Aabb::from_corners(DVec3::new(-1.0, -1.0, -1.0), DVec3::new(2.0, 2.0, 50.0)),
            &mut out,
        );
        assert_eq!(out, vec![0, 5, 6, 8]);
        bvh.query_aabb(&point, &mut out);
        assert_eq!(out, vec![6]);
    }

    #[test]
    fn zero_volume_boxes_are_valid_and_hit() {
        let point = Aabb::from_corners(DVec3::new(5.0, 5.0, 5.0), DVec3::new(5.0, 5.0, 5.0));
        let flat = Aabb::from_corners(DVec3::new(0.0, 0.0, 7.0), DVec3::new(2.0, 2.0, 7.0));
        let line = Aabb::from_corners(DVec3::new(8.0, 0.0, 0.0), DVec3::new(8.0, 0.0, 4.0));
        let bvh = Bvh::build(&[point, flat, line]);
        assert_eq!(bvh.len(), 3);
        assert!(bvh.validate().is_ok());
        assert_eq!(bvh.item_bounds(0), Some(point));

        let to_point = make_ray(DVec3::new(0.0, 5.0, 5.0), DVec3::X);
        assert_eq!(
            bvh.raycast(&to_point, 100.0),
            Some(BvhHit {
                item: 0,
                t: 5.0,
                point: DVec3::new(5.0, 5.0, 5.0),
            })
        );
        let to_flat = make_ray(DVec3::new(1.0, 1.0, 0.0), DVec3::Z);
        assert_eq!(
            bvh.raycast(&to_flat, 100.0),
            Some(BvhHit {
                item: 1,
                t: 7.0,
                point: DVec3::new(1.0, 1.0, 7.0),
            })
        );
        let to_line = make_ray(DVec3::new(8.0, 0.0, -1.0), DVec3::Z);
        assert_eq!(
            bvh.raycast(&to_line, 100.0),
            Some(BvhHit {
                item: 2,
                t: 1.0,
                point: DVec3::new(8.0, 0.0, 0.0),
            })
        );

        // A zero-direction component parallel to the flat plane still hits it.
        let in_plane = make_ray(DVec3::new(-1.0, 1.0, 7.0), DVec3::X);
        assert_eq!(
            bvh.raycast(&in_plane, 100.0).map(|hit| (hit.item, hit.t)),
            Some((1, 1.0))
        );
        let off_plane = make_ray(DVec3::new(-1.0, 1.0, 7.000_001), DVec3::X);
        assert!(bvh.raycast(&off_plane, 100.0).is_none());

        let mut out = Vec::new();
        bvh.query_aabb(
            &Aabb::from_corners(DVec3::new(5.0, 5.0, 5.0), DVec3::new(5.0, 5.0, 5.0)),
            &mut out,
        );
        assert_eq!(out, vec![0]);
        bvh.query_aabb(
            &Aabb::from_corners(DVec3::new(1.0, 1.0, 7.0), DVec3::new(1.0, 1.0, 7.0)),
            &mut out,
        );
        assert_eq!(out, vec![1]);
        bvh.query_aabb(
            &Aabb::from_corners(DVec3::new(8.0, 0.0, 2.0), DVec3::new(8.0, 0.0, 2.0)),
            &mut out,
        );
        assert_eq!(out, vec![2]);
        bvh.query_aabb(
            &Aabb::from_corners(DVec3::new(0.0, 0.0, 7.0), DVec3::new(2.0, 2.0, 7.0)),
            &mut out,
        );
        assert_eq!(out, vec![1]);
    }

    #[test]
    fn random_raycast_matches_brute_force_for_2000_boxes() {
        let bounds = random_boxes(2000, 0x5EED_0001);
        let bvh = Bvh::build(&bounds);
        assert_eq!(bvh.len(), 2000);
        assert!(bvh.validate().is_ok());

        let mut rng = Lcg::new(0x5EED_0002);
        let budgets = [8.0, 30.0, 120.0, 600.0];
        let mut hits = 0usize;
        let mut misses = 0usize;
        for _ in 0..500 {
            let ray = random_ray(&mut rng);
            let max_distance = budgets[rng.below(budgets.len() as u32) as usize];
            let expected = brute_raycast(&bounds, &ray, max_distance);
            let actual = bvh.raycast(&ray, max_distance);
            match (expected, actual) {
                (None, None) => misses += 1,
                (Some((expected_item, expected_t)), Some(hit)) => {
                    hits += 1;
                    assert_eq!(hit.item, expected_item, "nearest item mismatch");
                    assert!(
                        (hit.t - expected_t).abs() <= 1e-9 * expected_t.abs().max(1.0),
                        "entry distance mismatch: {} vs {expected_t}",
                        hit.t
                    );
                    assert!((0.0..=max_distance).contains(&hit.t));
                    assert_eq!(hit.point, ray.point_at(hit.t));
                }
                (expected, actual) => {
                    panic!("raycast mismatch: brute={expected:?}, bvh={actual:?}")
                }
            }
        }
        assert_eq!(hits + misses, 500);
        assert!(hits > 50, "expected many hits, got {hits}");
        assert!(misses > 20, "expected some misses, got {misses}");
    }

    #[test]
    fn random_filtered_sphere_hits_match_brute_force_for_2000_boxes() {
        let bounds = random_boxes(2000, 0x5EED_0011);
        let bvh = Bvh::build(&bounds);
        assert_eq!(bvh.len(), 2000);
        assert!(bvh.validate().is_ok());

        let mut rng = Lcg::new(0x5EED_0012);
        let budgets = [8.0, 30.0, 120.0, 600.0];
        let mut hits = 0usize;
        let mut misses = 0usize;
        let mut total_calls = 0usize;
        let mut total_candidates = 0usize;

        for _ in 0..500 {
            let ray = random_ray(&mut rng);
            let max_distance = budgets[rng.below(budgets.len() as u32) as usize];
            let mut calls: Vec<usize> = Vec::new();
            let mut running_best: Option<f64> = None;
            let actual = bvh.raycast_filtered(&ray, max_distance, |item| {
                assert!(!calls.contains(&item), "item {item} tested more than once");
                let Some(&bound) = bounds.get(item) else {
                    panic!("test called with out-of-range item {item}");
                };
                assert!(bound.is_valid(), "test called for invalid item {item}");
                let Some(entry) = bound.intersects_ray(&ray, 0.0, max_distance) else {
                    panic!("item {item} tested although its AABB is not hit within max_distance");
                };
                assert!(
                    entry < running_best.unwrap_or(f64::INFINITY),
                    "item {item} tested with entry {entry}, not closer than best {running_best:?}"
                );
                calls.push(item);
                let (center, radius) = sphere_for(bound);
                let hit = ray_sphere_entry(&ray, center, radius);
                if let Some(t) = hit {
                    if t.is_finite()
                        && (0.0..=max_distance).contains(&t)
                        && running_best.is_none_or(|best| t < best)
                    {
                        running_best = Some(t);
                    }
                }
                hit
            });
            total_calls += calls.len();
            total_candidates += bounds
                .iter()
                .filter(|bound| bound.intersects_ray(&ray, 0.0, max_distance).is_some())
                .count();

            let expected = brute_sphere_filtered(&bounds, &ray, max_distance);
            match (expected, actual) {
                (None, None) => misses += 1,
                (Some((_, expected_t)), Some((item, t))) => {
                    hits += 1;
                    assert!(
                        (t - expected_t).abs() <= 1e-9 * expected_t.abs().max(1.0),
                        "filtered distance mismatch: {t} vs {expected_t}"
                    );
                    assert!((0.0..=max_distance).contains(&t));
                    assert!(
                        calls.contains(&item),
                        "returned item {item} was never tested"
                    );
                    let (center, radius) = sphere_for(bounds[item]);
                    let own = ray_sphere_entry(&ray, center, radius);
                    assert!(
                        own.is_some_and(|own_t| (own_t - t).abs() <= 1e-9 * t.abs().max(1.0)),
                        "returned t {t} is not an exact hit of returned item {item}"
                    );
                }
                (expected, actual) => {
                    panic!("filtered mismatch: brute={expected:?}, bvh={actual:?}")
                }
            }
        }
        assert_eq!(hits + misses, 500);
        assert!(hits > 20, "expected sphere hits, got {hits}");
        assert!(misses > 20, "expected sphere misses, got {misses}");
        assert!(total_calls > 0);
        assert!(total_calls <= total_candidates);
        assert!(
            total_calls < total_candidates,
            "expected AABB pruning to skip candidates (tested {total_calls} of {total_candidates})"
        );
    }

    #[test]
    fn filtered_exact_hits_farther_than_other_aabb_entries() {
        let ray = make_ray(DVec3::ZERO, DVec3::Z);
        let bounds = vec![
            // A: AABB entry 1, exact hit 15 (far beyond B's and C's entries).
            Aabb::from_corners(DVec3::new(-1.0, -1.0, 1.0), DVec3::new(1.0, 1.0, 20.0)),
            // B: AABB entry 5, exact hit 6.
            Aabb::from_corners(DVec3::new(-2.0, -2.0, 5.0), DVec3::new(2.0, 2.0, 7.0)),
            // C: AABB entry 12, exact hit 13.
            Aabb::from_corners(DVec3::new(-0.5, -0.5, 12.0), DVec3::new(0.5, 0.5, 14.0)),
            // D: AABB entry 100, exact hit 101.
            Aabb::from_corners(DVec3::new(-1.0, -1.0, 100.0), DVec3::new(1.0, 1.0, 101.0)),
        ];
        let bvh = Bvh::build(&bounds);
        assert_eq!(bvh.stats().nodes, 1, "all four items fit in one leaf");

        let mut calls = Vec::new();
        let result = bvh.raycast_filtered(&ray, 1_000.0, |item| {
            calls.push(item);
            match item {
                0 => Some(15.0),
                1 => Some(6.0),
                2 => Some(13.0),
                _ => Some(101.0),
            }
        });
        assert_eq!(result, Some((1, 6.0)));
        assert_eq!(
            calls,
            vec![0, 1],
            "near-first leaf order tests A then B and prunes C/D once 6.0 is best"
        );

        // Brute force over the same exact-distance table agrees.
        let exact: [f64; 4] = [15.0, 6.0, 13.0, 101.0];
        let brute = exact
            .iter()
            .copied()
            .enumerate()
            .filter(|(item, t)| {
                bounds[*item].intersects_ray(&ray, 0.0, 1_000.0).is_some()
                    && (0.0..=1_000.0).contains(t)
            })
            .min_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        assert_eq!(brute, Some((1, 6.0)));
    }

    #[test]
    fn filtered_prunes_across_nodes_in_near_first_order() {
        let ray = make_ray(DVec3::ZERO, DVec3::Z);
        let mut bounds = vec![
            // Item 0: AABB entry 1, exact hit 15.
            Aabb::from_corners(DVec3::new(-1.0, -1.0, 1.0), DVec3::new(1.0, 1.0, 20.0)),
            // Item 1: AABB entry 5, exact hit 6.
            Aabb::from_corners(DVec3::new(-2.0, -2.0, 5.0), DVec3::new(2.0, 2.0, 7.0)),
            // Item 2: AABB entry 12, exact hit 13.
            Aabb::from_corners(DVec3::new(-0.5, -0.5, 12.0), DVec3::new(0.5, 0.5, 14.0)),
        ];
        // Seven decoy boxes far down the ray; they force a multi-node tree.
        for index in 0..7 {
            let z = 100.0 + index as f64;
            bounds.push(Aabb::from_corners(
                DVec3::new(-1.0, -1.0, z),
                DVec3::new(1.0, 1.0, z + 1.0),
            ));
        }
        let bvh = Bvh::build(&bounds);
        assert_eq!(bvh.len(), 10);
        assert!(bvh.stats().nodes > 1, "test needs a multi-node tree");

        let mut calls = Vec::new();
        let result = bvh.raycast_filtered(&ray, 1_000.0, |item| {
            calls.push(item);
            match item {
                0 => Some(15.0),
                1 => Some(6.0),
                2 => Some(13.0),
                _ => Some(200.0 + item as f64),
            }
        });
        assert_eq!(result, Some((1, 6.0)));
        assert_eq!(
            calls,
            vec![0, 1],
            "the near subtree must run first and prune C plus every decoy once 6.0 is best"
        );
    }

    #[test]
    fn filtered_rejects_invalid_exact_hits_and_bad_inputs() {
        let bounds = vec![
            Aabb::from_corners(DVec3::new(-1.0, -1.0, 1.0), DVec3::new(1.0, 1.0, 3.0)),
            Aabb::from_corners(DVec3::new(-1.0, -1.0, 2.0), DVec3::new(1.0, 1.0, 4.0)),
        ];
        let bvh = Bvh::build(&bounds);
        let ray = make_ray(DVec3::ZERO, DVec3::Z);
        let max_distance = 10.0;

        // Negative, NaN, infinite and beyond-max exact hits are ignored.
        for invalid in [-1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 10.5] {
            let result = bvh.raycast_filtered(&ray, max_distance, |_| Some(invalid));
            assert!(
                result.is_none(),
                "invalid exact hit {invalid} must be ignored"
            );
        }
        assert_eq!(
            bvh.raycast_filtered(&ray, max_distance, |_| Some(0.0)),
            Some((0, 0.0))
        );
        assert_eq!(
            bvh.raycast_filtered(&ray, max_distance, |_| Some(2.5)),
            Some((0, 2.5))
        );
        assert_eq!(
            bvh.raycast_filtered(&ray, max_distance, |_| Some(10.0)),
            Some((0, 10.0))
        );
        assert!(bvh
            .raycast_filtered(&ray, max_distance, |_| Some(10.000_001))
            .is_none());

        // Invalid or missing answers for the nearest candidate do not stop the
        // search: the next AABB candidate is still tested.
        let second = bvh.raycast_filtered(&ray, max_distance, |item| match item {
            0 => None,
            _ => Some(3.5),
        });
        assert_eq!(second, Some((1, 3.5)));
        let nan_then_hit = bvh.raycast_filtered(&ray, max_distance, |item| match item {
            0 => Some(f64::NAN),
            _ => Some(3.5),
        });
        assert_eq!(nan_then_hit, Some((1, 3.5)));
        let negative_then_hit = bvh.raycast_filtered(&ray, max_distance, |item| match item {
            0 => Some(-2.0),
            _ => Some(3.5),
        });
        assert_eq!(negative_then_hit, Some((1, 3.5)));

        // A nearer exact hit found later replaces a farther first answer.
        let farther = bvh.raycast_filtered(&ray, max_distance, |item| match item {
            0 => Some(4.0),
            _ => Some(2.5),
        });
        assert_eq!(farther, Some((1, 2.5)));

        // Bad ray and distance inputs must not invoke the closure at all.
        let mut calls = 0usize;
        let bad_rays = [
            Ray {
                origin: DVec3::new(f64::NAN, 0.0, 0.0),
                direction: DVec3::Z,
            },
            Ray {
                origin: DVec3::ZERO,
                direction: DVec3::new(f64::NAN, 0.0, 0.0),
            },
            Ray {
                origin: DVec3::ZERO,
                direction: DVec3::ZERO,
            },
            Ray {
                origin: DVec3::new(0.0, f64::INFINITY, 0.0),
                direction: DVec3::Z,
            },
        ];
        for bad in bad_rays {
            let result = bvh.raycast_filtered(&bad, max_distance, |_| {
                calls += 1;
                Some(1.0)
            });
            assert!(result.is_none());
        }
        for bad_distance in [f64::NAN, f64::NEG_INFINITY, -0.5, 0.0] {
            let result = bvh.raycast_filtered(&ray, bad_distance, |_| {
                calls += 1;
                Some(1.0)
            });
            assert!(result.is_none());
        }
        assert_eq!(calls, 0, "test closure must not run for rejected inputs");
        // +infinity is accepted as an unbounded budget.
        assert_eq!(
            bvh.raycast_filtered(&ray, f64::INFINITY, |_| Some(3.25)),
            Some((0, 3.25))
        );
        assert_eq!(
            bvh.raycast_filtered(&ray, f64::INFINITY, |_| Some(1.0e12)),
            Some((0, 1.0e12))
        );
    }

    #[test]
    fn origin_inside_zero_direction_and_axis_aligned_rays() {
        let bounds = vec![Aabb::from_corners(DVec3::ZERO, DVec3::new(2.0, 2.0, 2.0))];
        let bvh = Bvh::build(&bounds);

        let inside = make_ray(DVec3::new(1.0, 1.0, 1.0), DVec3::X);
        let hit = bvh.raycast(&inside, 10.0);
        let Some(hit) = hit else {
            panic!("expected hit from inside");
        };
        assert_eq!(hit.item, 0);
        assert_eq!(hit.t, 0.0);
        assert_eq!(hit.point, inside.origin);
        assert_eq!(
            bvh.raycast_filtered(&inside, 10.0, |_| Some(0.0)),
            Some((0, 0.0))
        );
        assert_eq!(
            bvh.raycast_filtered(&inside, 10.0, |_| Some(1.25)),
            Some((0, 1.25))
        );
        // Starting inside and pointing away still enters at t = 0.
        let away = make_ray(DVec3::new(1.0, 1.0, 1.0), DVec3::NEG_X);
        assert_eq!(bvh.raycast(&away, 10.0).map(|hit| hit.t), Some(0.0));

        // Axis-aligned ray: zero y/z direction components; x supplies entry.
        let along_x = make_ray(DVec3::new(-5.0, 1.0, 1.0), DVec3::X);
        let hit = bvh.raycast(&along_x, 100.0);
        let Some(hit) = hit else {
            panic!("expected axis-aligned hit");
        };
        assert!((hit.t - 5.0).abs() <= 1e-12);
        assert_eq!(hit.point, DVec3::new(0.0, 1.0, 1.0));

        // Grazing the maximum y plane counts as a hit; just outside misses.
        let grazing = make_ray(DVec3::new(-5.0, 2.0, 1.0), DVec3::X);
        assert!(bvh.raycast(&grazing, 100.0).is_some());
        let outside = make_ray(DVec3::new(-5.0, 2.000_001, 1.0), DVec3::X);
        assert!(bvh.raycast(&outside, 100.0).is_none());
        assert!(bvh
            .raycast_filtered(&outside, 100.0, |_| panic!("must not be tested"))
            .is_none());

        // Negative direction.
        let backwards = make_ray(DVec3::new(1.0, 1.0, 5.0), DVec3::NEG_Z);
        let hit = bvh.raycast(&backwards, 100.0);
        let Some(hit) = hit else {
            panic!("expected backwards hit");
        };
        assert!((hit.t - 3.0).abs() <= 1e-12);
        assert_eq!(hit.point, DVec3::new(1.0, 1.0, 2.0));

        // The max-distance boundary is inclusive; just below it misses.
        assert!(bvh.raycast(&along_x, 5.0).is_some());
        assert!(bvh.raycast(&along_x, 4.999_999).is_none());
        assert_eq!(
            bvh.raycast_filtered(&along_x, 5.0, |_| Some(4.0)),
            Some((0, 4.0))
        );
        assert!(bvh
            .raycast_filtered(&along_x, 4.999_999, |_| panic!("must not be tested"))
            .is_none());

        // max_distance must be positive: zero rejects even an origin-inside hit.
        let on_corner = make_ray(DVec3::ZERO, DVec3::X);
        assert!(bvh.raycast(&on_corner, 0.0).is_none());
        assert!(bvh.raycast(&along_x, 0.0).is_none());
        assert!(bvh
            .raycast_filtered(&on_corner, 0.0, |_| panic!("must not be tested"))
            .is_none());
        assert!(bvh
            .raycast_filtered(&along_x, 0.0, |_| panic!("must not be tested"))
            .is_none());

        // +infinity is unbounded and still reports the t = 0 entry.
        assert_eq!(
            bvh.raycast(&on_corner, f64::INFINITY).map(|hit| hit.t),
            Some(0.0)
        );
        assert_eq!(
            bvh.raycast(&along_x, f64::INFINITY).map(|hit| hit.t),
            Some(5.0)
        );
        assert_eq!(
            bvh.raycast_filtered(&along_x, f64::INFINITY, |_| Some(4.0)),
            Some((0, 4.0))
        );
    }

    #[test]
    fn raycast_rejects_nan_negative_and_non_finite_inputs() {
        let bounds = vec![
            Aabb::from_corners(DVec3::ZERO, DVec3::ONE),
            Aabb {
                min: DVec3::new(f64::NAN, 0.0, 0.0),
                max: DVec3::ONE,
            },
            Aabb {
                min: DVec3::ZERO,
                max: DVec3::new(f64::INFINITY, 1.0, 1.0),
            },
        ];
        let bvh = Bvh::build(&bounds);
        assert_eq!(bvh.len(), 1);
        assert!(bvh.validate().is_ok());

        let good = make_ray(DVec3::new(-5.0, 0.5, 0.5), DVec3::X);
        let bad_rays = [
            Ray {
                origin: DVec3::new(f64::NAN, 0.0, 0.0),
                direction: DVec3::X,
            },
            Ray {
                origin: DVec3::new(0.0, f64::INFINITY, 0.0),
                direction: DVec3::X,
            },
            Ray {
                origin: DVec3::new(0.0, 0.0, f64::NEG_INFINITY),
                direction: DVec3::X,
            },
            Ray {
                origin: DVec3::ZERO,
                direction: DVec3::new(f64::NAN, 0.0, 0.0),
            },
            Ray {
                origin: DVec3::ZERO,
                direction: DVec3::new(f64::INFINITY, 0.0, 0.0),
            },
            Ray {
                origin: DVec3::ZERO,
                direction: DVec3::ZERO,
            },
            Ray {
                origin: DVec3::ZERO,
                direction: DVec3::splat(f64::NAN),
            },
        ];
        for bad in bad_rays {
            assert!(bvh.raycast(&bad, 10.0).is_none());
            let mut called = false;
            let result = bvh.raycast_filtered(&bad, 10.0, |_| {
                called = true;
                Some(1.0)
            });
            assert!(result.is_none());
            assert!(!called);
        }
        for bad_distance in [f64::NAN, f64::NEG_INFINITY, -0.25, 0.0] {
            assert!(bvh.raycast(&good, bad_distance).is_none());
            let mut called = false;
            let result = bvh.raycast_filtered(&good, bad_distance, |_| {
                called = true;
                Some(1.0)
            });
            assert!(result.is_none());
            assert!(!called);
        }
        // +infinity is accepted and means unbounded.
        let unbounded = bvh.raycast(&good, f64::INFINITY);
        let Some(unbounded) = unbounded else {
            panic!("+infinity must mean unbounded");
        };
        assert_eq!(unbounded.item, 0);
        assert!((unbounded.t - 5.0).abs() <= 1e-12);
        assert_eq!(
            bvh.raycast_filtered(&good, f64::INFINITY, |_| Some(2.0)),
            Some((0, 2.0))
        );
        let hit = bvh.raycast(&good, 10.0);
        let Some(hit) = hit else {
            panic!("valid ray should still hit after rejected queries");
        };
        assert!((hit.t - 5.0).abs() <= 1e-12);
        assert_eq!(hit.item, 0);
    }

    #[test]
    fn query_aabb_matches_brute_force_including_touching() {
        let mut rng = Lcg::new(0xC0FF_EE01);
        let mut bounds: Vec<Aabb> = (0..400)
            .map(|_| {
                let center = DVec3::new(
                    rng.range(-50.0, 50.0),
                    rng.range(-50.0, 50.0),
                    rng.range(-50.0, 50.0),
                );
                let half = DVec3::new(
                    rng.range(0.05, 6.0),
                    rng.range(0.05, 6.0),
                    rng.range(0.05, 6.0),
                );
                Aabb::from_center_half(center, half)
            })
            .collect();
        // Invalid bounds are sprinkled into the input; they must never return.
        bounds.push(Aabb::empty());
        bounds.push(Aabb {
            min: DVec3::splat(5.0),
            max: DVec3::splat(-5.0),
        });
        let bvh = Bvh::build(&bounds);
        assert_eq!(bvh.len(), 400);
        assert!(bvh.validate().is_ok());

        let mut out = vec![usize::MAX, 0, 1234];
        for _ in 0..150 {
            let low = DVec3::new(
                rng.range(-60.0, 55.0),
                rng.range(-60.0, 55.0),
                rng.range(-60.0, 55.0),
            );
            let extent = DVec3::new(
                rng.range(0.0, 30.0),
                rng.range(0.0, 30.0),
                rng.range(0.0, 30.0),
            );
            let query = Aabb {
                min: low,
                max: low + extent,
            };
            bvh.query_aabb(&query, &mut out);
            let expected = brute_query_aabb(&bounds, &query);
            assert_eq!(out, expected);
            assert!(
                out.windows(2).all(|pair| pair[0] < pair[1]),
                "results must be sorted and unique"
            );
        }

        // Explicit touching cases (closed-interval AABB semantics).
        let touching = vec![
            Aabb::from_corners(DVec3::new(0.0, 0.0, 0.0), DVec3::new(1.0, 1.0, 1.0)),
            Aabb::from_corners(DVec3::new(1.0, 0.0, 0.0), DVec3::new(2.0, 1.0, 1.0)),
            Aabb::from_corners(DVec3::new(0.0, 1.0, 0.0), DVec3::new(1.0, 2.0, 1.0)),
            Aabb::from_corners(DVec3::new(0.0, 0.0, 1.0), DVec3::new(1.0, 1.0, 2.0)),
            Aabb::from_corners(DVec3::new(1.0, 1.0, 1.0), DVec3::new(2.0, 2.0, 2.0)),
            Aabb::from_corners(DVec3::new(3.0, 3.0, 3.0), DVec3::new(4.0, 4.0, 4.0)),
        ];
        let bvh = Bvh::build(&touching);
        let point = Aabb::from_corners(DVec3::splat(1.0), DVec3::splat(1.0));
        bvh.query_aabb(&point, &mut out);
        assert_eq!(out, vec![0, 1, 2, 3, 4]);
        assert_eq!(out, brute_query_aabb(&touching, &point));

        let face = Aabb::from_corners(DVec3::new(1.0, 0.25, 0.25), DVec3::new(1.0, 0.75, 0.75));
        bvh.query_aabb(&face, &mut out);
        assert_eq!(out, vec![0, 1]);

        let corner_contact =
            Aabb::from_corners(DVec3::new(2.0, 2.0, 2.0), DVec3::new(2.5, 2.5, 2.5));
        bvh.query_aabb(&corner_contact, &mut out);
        assert_eq!(out, vec![4]);

        let just_apart = Aabb::from_corners(
            DVec3::new(2.0 + 1.0e-9, 2.0 + 1.0e-9, 2.0 + 1.0e-9),
            DVec3::new(2.5, 2.5, 2.5),
        );
        bvh.query_aabb(&just_apart, &mut out);
        assert!(out.is_empty());

        let none = Aabb::from_corners(DVec3::new(10.0, 10.0, 10.0), DVec3::new(11.0, 11.0, 11.0));
        bvh.query_aabb(&none, &mut out);
        assert!(out.is_empty());
        assert_eq!(out, brute_query_aabb(&touching, &none));
    }

    #[test]
    fn query_aabb_clears_output_and_rejects_invalid_queries() {
        let bounds = vec![Aabb::from_corners(DVec3::ZERO, DVec3::ONE), Aabb::empty()];
        let bvh = Bvh::build(&bounds);
        let queries = [
            Aabb::empty(),
            Aabb {
                min: DVec3::new(1.0, 0.0, 0.0),
                max: DVec3::new(0.0, 1.0, 1.0),
            },
            Aabb {
                min: DVec3::new(f64::NAN, 0.0, 0.0),
                max: DVec3::ONE,
            },
            Aabb {
                min: DVec3::ZERO,
                max: DVec3::new(f64::INFINITY, 1.0, 1.0),
            },
            Aabb {
                min: DVec3::ZERO,
                max: DVec3::splat(f64::NAN),
            },
        ];
        let mut out = Vec::new();
        for query in queries {
            out.clear();
            out.extend([7, 8, 9]);
            bvh.query_aabb(&query, &mut out);
            assert!(
                out.is_empty(),
                "invalid query {query:?} must produce no items"
            );
        }

        // A valid query replaces previous content instead of appending to it.
        out.extend([7, 8, 9]);
        bvh.query_aabb(&Aabb::from_corners(DVec3::ZERO, DVec3::ONE), &mut out);
        assert_eq!(out, vec![0]);

        // An empty BVH also clears the output.
        let empty = Bvh::build(&[]);
        out.extend([42]);
        empty.query_aabb(&Aabb::from_corners(DVec3::ZERO, DVec3::ONE), &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn ray_origin_far_from_world_origin_preserves_f64_precision() {
        let x = 45_000.0_f64;
        let z = 32_000.0_f64;
        // Two 1 mm boxes about 45 km from the world origin.
        let tiny_a = Aabb::from_corners(
            DVec3::new(x, 0.0, z),
            DVec3::new(x + 0.001, 0.001, z + 0.001),
        );
        let tiny_b = Aabb::from_corners(
            DVec3::new(x + 0.002, 0.0, z),
            DVec3::new(x + 0.004, 0.001, z + 0.001),
        );
        let bounds = vec![tiny_a, tiny_b];
        let bvh = Bvh::build(&bounds);
        assert!(bvh.validate().is_ok());

        // With f32 these distinct millimetre coordinates collapse to the same
        // values, so f32 picking at 45 km could neither separate the boxes nor
        // tell whether a ray grazed them.
        assert_eq!((x + 0.001) as f32, x as f32);
        assert_eq!((x + 0.002) as f32, (x + 0.004) as f32);
        assert_eq!((z + 0.0005) as f32, z as f32);
        assert_eq!((z + 0.0015) as f32, (z + 0.001) as f32);

        let near_a = make_ray(DVec3::new(x - 0.0005, 0.0005, z + 0.0005), DVec3::X);
        let hit = bvh.raycast(&near_a, 100.0);
        let Some(hit) = hit else {
            panic!("expected f64 hit on the tiny far-away box");
        };
        assert_eq!(hit.item, 0);
        assert!((hit.t - 0.0005).abs() <= 1e-10, "far hit t = {}", hit.t);
        assert!(
            (hit.point - DVec3::new(x, 0.0005, z + 0.0005)).length() <= 1e-12,
            "far hit point = {:?}",
            hit.point
        );

        // A ray from 44990 hits the same box exactly 10 m later.
        let from_44990 = make_ray(DVec3::new(44_990.0, 0.0005, z + 0.0005), DVec3::X);
        let hit = bvh.raycast(&from_44990, 100.0);
        let Some(hit) = hit else {
            panic!("expected far-origin hit");
        };
        assert_eq!(hit.item, 0);
        assert!((hit.t - 10.0).abs() <= 1e-10, "far origin t = {}", hit.t);

        // A ray starting in the 1 mm gap hits only the second box.
        let in_gap = make_ray(DVec3::new(x + 0.0015, 0.0005, z + 0.0005), DVec3::X);
        let hit = bvh.raycast(&in_gap, 100.0);
        let Some(hit) = hit else {
            panic!("expected gap ray to hit the second box");
        };
        assert_eq!(hit.item, 1);
        assert!((hit.t - 0.0005).abs() <= 1e-10, "gap hit t = {}", hit.t);

        // 0.5 mm above the boxes: misses in f64 even though f32 would round the
        // ray and the box tops to the same coordinate.
        let off_z = make_ray(DVec3::new(x - 0.0005, 0.0005, z + 0.0015), DVec3::X);
        assert!(bvh.raycast(&off_z, 100.0).is_none());
        assert!(bvh
            .raycast_filtered(&off_z, 100.0, |_| panic!("must not be tested"))
            .is_none());

        // Filtered exact-hit traversal keeps the same f64 precision.
        let mut tested = Vec::new();
        let filtered = bvh.raycast_filtered(&near_a, 100.0, |item| {
            tested.push(item);
            match item {
                0 => Some(x + 0.0002 - near_a.origin.x),
                _ => Some(x + 0.0022 - near_a.origin.x),
            }
        });
        let Some((item, t)) = filtered else {
            panic!("expected a filtered far hit");
        };
        assert_eq!(item, 0);
        assert!((t - 0.0007).abs() <= 1e-10, "filtered far t = {t}");
        assert_eq!(
            tested,
            vec![0],
            "the far box must be pruned after the near hit"
        );

        let (center, radius) = sphere_for(tiny_a);
        let expected_sphere = ray_sphere_entry(&near_a, center, radius);
        let Some(expected_sphere) = expected_sphere else {
            panic!("sphere must be hit");
        };
        let filtered_sphere = bvh.raycast_filtered(&near_a, 100.0, |item| {
            let (center, radius) = sphere_for(bounds[item]);
            ray_sphere_entry(&near_a, center, radius)
        });
        let Some((item, t)) = filtered_sphere else {
            panic!("expected filtered sphere hit");
        };
        assert_eq!(item, 0);
        assert!((t - expected_sphere).abs() <= 1e-10);

        // All four sample rays agree with a brute-force scan over the f64 data.
        for ray in [&near_a, &from_44990, &in_gap, &off_z] {
            let expected = brute_raycast(&bounds, ray, 100.0);
            let actual = bvh.raycast(ray, 100.0);
            match (expected, actual) {
                (None, None) => {}
                (Some((expected_item, expected_t)), Some(hit)) => {
                    assert_eq!(hit.item, expected_item);
                    assert!((hit.t - expected_t).abs() <= 1e-12 * expected_t.abs().max(1.0));
                }
                other => panic!("far-origin brute mismatch: {other:?}"),
            }
        }

        // Query precision: tiny offsets near 45 km must be respected.
        let mut out = Vec::new();
        bvh.query_aabb(
            &Aabb::from_corners(
                DVec3::new(x + 0.0009, 0.0001, z + 0.0009),
                DVec3::new(x + 0.0011, 0.0002, z + 0.0011),
            ),
            &mut out,
        );
        assert_eq!(out, vec![0]);

        // A 0.1 mm gap between the boxes is not bridged.
        let gap_query = Aabb::from_corners(
            DVec3::new(x + 0.0011, 0.0001, z + 0.0001),
            DVec3::new(x + 0.0019, 0.0002, z + 0.0002),
        );
        bvh.query_aabb(&gap_query, &mut out);
        assert!(
            out.is_empty(),
            "f32-rounded query would have touched both boxes here"
        );
        assert_eq!(out, brute_query_aabb(&bounds, &gap_query));

        // A query 0.5 mm above the boxes does not intersect them either.
        let above_query = Aabb::from_corners(
            DVec3::new(x, 0.0, z + 0.0015),
            DVec3::new(x + 0.001, 0.001, z + 0.002),
        );
        bvh.query_aabb(&above_query, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn validate_detects_broken_invariants() {
        let bounds: Vec<Aabb> = (0..24)
            .map(|index| {
                let offset = index as f64;
                Aabb::from_corners(
                    DVec3::new(offset, 0.0, offset),
                    DVec3::new(offset + 0.5, 1.0, offset + 0.5),
                )
            })
            .collect();
        let good = Bvh::build(&bounds);
        assert!(good.validate().is_ok());
        assert!(good.stats().nodes > 1);
        assert_eq!(good.stats().items, bounds.len());

        let mut wrong_items = good.clone();
        wrong_items.stats.items += 1;
        assert!(wrong_items.validate().is_err());

        let mut wrong_nodes = good.clone();
        wrong_nodes.stats.nodes -= 1;
        assert!(wrong_nodes.validate().is_err());

        let mut wrong_depth = good.clone();
        wrong_depth.stats.max_depth += 1;
        assert!(wrong_depth.validate().is_err());

        let mut wrong_leaves = good.clone();
        wrong_leaves.stats.leaves -= 1;
        assert!(wrong_leaves.validate().is_err());

        let mut wrong_bounds = good.clone();
        wrong_bounds.nodes[0].bounds = Aabb::empty();
        assert!(wrong_bounds.validate().is_err());

        let mut wrong_index = good.clone();
        let duplicate = wrong_index.indices[1];
        wrong_index.indices[0] = duplicate;
        assert!(wrong_index.validate().is_err());

        let mut wrong_item_bounds = good.clone();
        wrong_item_bounds.item_bounds[0] = Aabb::empty();
        assert!(wrong_item_bounds.validate().is_err());
        assert_eq!(wrong_item_bounds.item_bounds(0), None);

        let mut missing_node = good.clone();
        missing_node.nodes.pop();
        missing_node.stats.nodes -= 1;
        assert!(missing_node.validate().is_err());

        let mut broken_leaf = good.clone();
        let leaf_position = broken_leaf
            .nodes
            .iter()
            .position(|node| node.count > 0 && node.count < MAX_LEAF_ITEMS as u32 + 1);
        let Some(leaf_position) = leaf_position else {
            panic!("expected at least one leaf");
        };
        broken_leaf.nodes[leaf_position].count = 0;
        assert!(broken_leaf.validate().is_err());
    }

    #[test]
    fn sixty_thousand_boxes_build_and_query_sanity() {
        let mut rng = Lcg::new(0x60_0000_0001);
        let bounds: Vec<Aabb> = (0..60_000)
            .map(|_| {
                let center = DVec3::new(
                    rng.range(-2_000.0, 2_000.0),
                    rng.range(-10.0, 10.0),
                    rng.range(-2_000.0, 2_000.0),
                );
                let half = DVec3::new(
                    rng.range(0.05, 0.5),
                    rng.range(0.05, 0.5),
                    rng.range(0.05, 0.5),
                );
                Aabb::from_center_half(center, half)
            })
            .collect();

        let build_start = Instant::now();
        let bvh = Bvh::build(&bounds);
        let build_elapsed = build_start.elapsed();
        let stats = bvh.stats();
        assert_eq!(stats.items, 60_000);
        assert_eq!(bvh.len(), 60_000);
        assert_eq!(stats.nodes, stats.leaves * 2 - 1);
        assert!(stats.leaves <= stats.items);
        assert!(stats.leaves * MAX_LEAF_ITEMS >= stats.items);
        assert!(
            (8..=20).contains(&stats.max_depth),
            "unexpected depth {}",
            stats.max_depth
        );

        let validate_start = Instant::now();
        assert!(bvh.validate().is_ok());
        let validate_elapsed = validate_start.elapsed();

        // Bulk query over a dense region, checked against brute force.
        let query = Aabb::from_corners(
            DVec3::new(-250.0, -100.0, -250.0),
            DVec3::new(250.0, 100.0, 250.0),
        );
        let query_start = Instant::now();
        let mut found = Vec::new();
        bvh.query_aabb(&query, &mut found);
        let query_elapsed = query_start.elapsed();
        let expected = brute_query_aabb(&bounds, &query);
        assert_eq!(found, expected);
        assert!(!found.is_empty());

        // A couple of thousand rays through the hot path, plus a few brute-force
        // spot checks so a broken traversal cannot pass unnoticed.
        let mut ray_rng = Lcg::new(0x60_0000_0002);
        let ray_start = Instant::now();
        let mut ray_hits = 0usize;
        for _ in 0..2_000 {
            let ray = far_scene_ray(&mut ray_rng);
            if let Some(hit) = bvh.raycast(&ray, 10_000.0) {
                ray_hits += 1;
                assert!((0.0..=10_000.0).contains(&hit.t));
                assert_eq!(hit.point, ray.point_at(hit.t));
                assert!(bounds[hit.item]
                    .intersects_ray(&ray, 0.0, 10_000.0)
                    .is_some_and(|entry| (entry - hit.t).abs() <= 1e-9 * hit.t.max(1.0)));
            }
        }
        let ray_elapsed = ray_start.elapsed();
        assert!(
            ray_hits > 100,
            "expected a healthy number of ray hits, got {ray_hits}"
        );

        let mut spot_rng = Lcg::new(0x60_0000_0003);
        let mut spot_hits = 0usize;
        for _ in 0..24 {
            let ray = far_scene_ray(&mut spot_rng);
            let expected = brute_raycast(&bounds, &ray, 10_000.0);
            let actual = bvh.raycast(&ray, 10_000.0);
            match (expected, actual) {
                (None, None) => {}
                (Some((expected_item, expected_t)), Some(hit)) => {
                    spot_hits += 1;
                    assert_eq!(hit.item, expected_item);
                    assert!((hit.t - expected_t).abs() <= 1e-9 * expected_t.max(1.0));
                }
                (expected, actual) => {
                    panic!("60k spot mismatch: brute={expected:?}, bvh={actual:?}")
                }
            }
        }
        assert!(spot_hits > 0);

        eprintln!(
            "60k BVH: build {build_elapsed:?}, validate {validate_elapsed:?}, query {query_elapsed:?} \
             ({} hits), 2000 raycasts {ray_elapsed:?} ({ray_hits} hits), stats {stats:?}",
            found.len()
        );
    }

    fn far_scene_ray(rng: &mut Lcg) -> Ray {
        let origin = DVec3::new(
            rng.range(-2_200.0, 2_200.0),
            rng.range(-20.0, 20.0),
            rng.range(-2_200.0, 2_200.0),
        );
        let target = DVec3::new(
            rng.range(-2_000.0, 2_000.0),
            rng.range(-10.0, 10.0),
            rng.range(-2_000.0, 2_000.0),
        );
        make_ray(origin, target - origin)
    }
}
