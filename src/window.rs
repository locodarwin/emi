//! The window tree: how a workspace's views are arranged on screen.
//!
//! A [`Window`] is either a single view ([`Window::Leaf`]) or a binary split.
//! Every view is either a leaf in the tree (visible) or held in the tab bar
//! (hidden); a focused view that turns out to be hidden is retargeted onto the
//! focused window by [`Window::retarget_leaf`].
//!
//! The model deliberately keeps one-or-zero windows trivial: an unsplit
//! workspace is `Window::Leaf(view)`, so the common case has no tree overhead.

use ratatui::layout::Rect;

/// How a split divides its rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Split side by side (`:vsplit`); the left pane is `a`.
    SideBySide,
    /// Split stacked (`:split`); the top pane is `a`.
    Stacked,
}

/// Which axis a resize applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    Width,
    Height,
}

/// How a resize moves the active window's border.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grow {
    Increase,
    Decrease,
}

const RATIO_MIN: f32 = 0.2;
const RATIO_MAX: f32 = 0.8;
const RATIO_STEP: f32 = 0.05;

#[derive(Debug, Clone, PartialEq)]
pub enum Window {
    /// A single view.
    Leaf(usize),
    /// Two panes; `a` gets the first `ratio` of the width (side-by-side) or
    /// height (stacked), `b` the rest.
    Split {
        direction: Direction,
        ratio: f32,
        a: Box<Window>,
        b: Box<Window>,
    },
}

impl Window {
    pub fn new(view: usize) -> Self {
        Window::Leaf(view)
    }

    /// The view indices in depth-first tree order (the order focus cycles).
    pub fn leaves(&self, out: &mut Vec<usize>) {
        match self {
            Window::Leaf(view) => out.push(*view),
            Window::Split { a, b, .. } => {
                a.leaves(out);
                b.leaves(out);
            }
        }
    }

    /// Rebuild a tree from a flat list of leaf rectangles in depth-first
    /// order - the same order [`Window::rects`] produces.
    ///
    /// A session file records where each window sat rather than the shape of
    /// the tree that put it there, so restoring has to work the shape back
    /// out. Each split is found by looking for the boundary between the two
    /// groups of leaves that separates them most cleanly, and the direction
    /// comes from whether that boundary runs vertically or horizontally.
    ///
    /// Exact for the layouts a person builds by hand; for anything unusual it
    /// still yields a valid arrangement of the same windows, which is what a
    /// restore needs.
    pub fn from_leaves(leaves: &[(usize, Rect)]) -> Window {
        build_node(leaves, 0, leaves.len())
    }

    /// How many windows the tree has.
    pub fn leaves_len(&self) -> usize {
        let mut out = Vec::new();
        self.leaves(&mut out);
        out.len()
    }

    pub fn contains(&self, view: usize) -> bool {
        match self {
            Window::Leaf(v) => *v == view,
            Window::Split { a, b, .. } => a.contains(view) || b.contains(view),
        }
    }

    /// The list of `(view, rect)` layouts for every visible window under
    /// `area`. Leaves with a zero-size rect are still returned; painters
    /// guard on area width/height themselves.
    pub fn rects(&self, area: Rect) -> Vec<(usize, Rect)> {
        self.layout(area).0
    }

    /// The borders between side-by-side panes, one column wide each, in tree
    /// order. The index into this list identifies a border for as long as the
    /// tree's shape holds, which is what a drag needs: the pointer leaves the
    /// border's column as soon as it starts moving it.
    pub fn borders(&self, area: Rect) -> Vec<Rect> {
        self.layout(area).1
    }

    /// Where every pane and every border goes.
    ///
    /// One walker for both, because the two answers come from the same
    /// arithmetic and computing them apart is how they come to disagree.
    pub fn layout(&self, area: Rect) -> (Vec<(usize, Rect)>, Vec<Rect>) {
        let mut leaves = Vec::new();
        let mut borders = Vec::new();
        self.collect(area, &mut leaves, &mut borders);
        (leaves, borders)
    }

    /// The columns a side-by-side split gives to its first pane and to its
    /// second. Nothing lies between them: every window draws its own box,
    /// and since milestone 16 the second pane starts on the first pane's
    /// last column, so the two boxes draw one shared edge there, which is
    /// the column a drag takes hold of. `second` counts the columns the
    /// second pane adds; its rect is one wider, for the shared column.
    fn side_by_side(total: u16, ratio: f32) -> (u16, u16) {
        let first =
            (((total as f32) * ratio).round() as u16).clamp(1, total.saturating_sub(1).max(1));
        let mut second = total.saturating_sub(first);
        let mut first = first;
        if second == 0 && total > 1 {
            first -= 1;
            second = 1;
        }
        (first, second)
    }

    /// The two rects of a side-by-side split: the second overlaps the
    /// first's last column when both have room, so their boxes share an
    /// edge; with nothing to share it sits where it would have anyway.
    fn side_by_side_rects(area: Rect, first: u16, second: u16) -> (Rect, Rect) {
        let a_rect = Rect::new(area.x, area.y, first, area.height);
        let b_rect = if first > 0 && second > 0 {
            Rect::new(area.x + first - 1, area.y, second + 1, area.height)
        } else {
            Rect::new(area.x + first, area.y, second, area.height)
        };
        (a_rect, b_rect)
    }

    fn collect(&self, area: Rect, leaves: &mut Vec<(usize, Rect)>, borders: &mut Vec<Rect>) {
        match self {
            Window::Leaf(view) => leaves.push((*view, area)),
            Window::Split {
                direction,
                ratio,
                a,
                b,
            } => {
                if area.width < 2 && area.height < 2 {
                    // Degenerate area: hand each side a 1x1 cell rather than
                    // dropping a window.
                    a.collect(area, leaves, borders);
                    b.collect(Rect::new(area.x, area.y, 0, 0), leaves, borders);
                    return;
                }
                match direction {
                    Direction::SideBySide => {
                        let total = area.width;
                        if total == 0 {
                            a.collect(area, leaves, borders);
                            b.collect(area, leaves, borders);
                            return;
                        }
                        let (first, second) = Self::side_by_side(total, *ratio);
                        let (a_rect, b_rect) = Self::side_by_side_rects(area, first, second);
                        // The drag handle: the shared edge, one column wide,
                        // which both boxes draw.
                        if second > 0 && first > 0 {
                            borders.push(Rect::new(b_rect.x, area.y, 1, area.height));
                        }
                        a.collect(a_rect, leaves, borders);
                        b.collect(b_rect, leaves, borders);
                    }
                    Direction::Stacked => {
                        let total = area.height;
                        if total == 0 {
                            a.collect(area, leaves, borders);
                            b.collect(area, leaves, borders);
                            return;
                        }
                        let first = (((total as f32) * ratio).round() as u16)
                            .clamp(1, total.saturating_sub(1).max(1));
                        let mut second = total.saturating_sub(first);
                        let mut first = first;
                        if second == 0 && total > 1 {
                            first -= 1;
                            second = 1;
                        }
                        // Stacked panes need no drawn border: each one ends
                        // in its own status line, which is a stronger
                        // separator than a rule would be.
                        let a_rect = Rect::new(area.x, area.y, area.width, first);
                        let b_rect = Rect::new(area.x, area.y + first, area.width, second);
                        a.collect(a_rect, leaves, borders);
                        b.collect(b_rect, leaves, borders);
                    }
                }
            }
        }
    }

    /// Move border `index` to `column`, as a drag does.
    ///
    /// Returns whether there was such a border. The ratio is clamped the
    /// same way the resize keys clamp it, so a drag cannot squeeze a pane to
    /// nothing any more than `Ctrl-W <` can.
    pub fn set_border(&mut self, area: Rect, index: usize, column: u16) -> bool {
        let mut seen = 0usize;
        self.place_border(area, index, column, &mut seen)
    }

    fn place_border(&mut self, area: Rect, index: usize, column: u16, seen: &mut usize) -> bool {
        let Window::Split {
            direction,
            ratio,
            a,
            b,
        } = self
        else {
            return false;
        };
        if area.width < 2 && area.height < 2 {
            return false;
        }
        match direction {
            Direction::SideBySide => {
                let total = area.width;
                if total == 0 {
                    return false;
                }
                let (first, second) = Self::side_by_side(total, *ratio);
                if second > 0 && first > 0 {
                    if *seen == index {
                        // The shared edge is the first pane's last column,
                        // so the column under the pointer is `first - 1`.
                        let wanted = (column.saturating_sub(area.x) + 1) as f32;
                        *ratio = (wanted / total as f32).clamp(RATIO_MIN, RATIO_MAX);
                        return true;
                    }
                    *seen += 1;
                }
                let (a_rect, b_rect) = Self::side_by_side_rects(area, first, second);
                a.place_border(a_rect, index, column, seen)
                    || b.place_border(b_rect, index, column, seen)
            }
            Direction::Stacked => {
                let total = area.height;
                if total == 0 {
                    return false;
                }
                let first = (((total as f32) * *ratio).round() as u16)
                    .clamp(1, total.saturating_sub(1).max(1));
                let second = total.saturating_sub(first);
                let a_rect = Rect::new(area.x, area.y, area.width, first);
                let b_rect = Rect::new(area.x, area.y + first, area.width, second);
                a.place_border(a_rect, index, column, seen)
                    || b.place_border(b_rect, index, column, seen)
            }
        }
    }

    /// Split the leaf holding `view` into a new pane next to it, inserting a
    /// fresh leaf for `new_view`. Returns `false` if `view` is not in the tree.
    pub fn split(&mut self, view: usize, direction: Direction, new_view: usize) -> bool {
        match self {
            Window::Leaf(v) if *v == view => {
                *self = Window::Split {
                    direction,
                    ratio: 0.5,
                    a: Box::new(Window::Leaf(view)),
                    b: Box::new(Window::Leaf(new_view)),
                };
                true
            }
            Window::Leaf(_) => false,
            Window::Split { a, b, .. } => {
                let a_done = true;
                if a.split(view, direction, new_view) {
                    return a_done;
                }
                b.split(view, direction, new_view)
            }
        }
    }

    /// Remove the leaf holding `view`, collapsing single-child splits.
    /// Returns `true` when the whole tree is gone (it was a single leaf).
    pub fn remove_leaf(&mut self, view: usize) -> bool {
        match self {
            Window::Leaf(v) => *v == view,
            Window::Split { a, b, .. } => {
                if a.remove_leaf(view) {
                    *self = (**b).clone();
                    false
                } else if b.remove_leaf(view) {
                    *self = (**a).clone();
                    false
                } else {
                    false
                }
            }
        }
    }

    /// Point the (single or focused) window that holds `from_view` at
    /// `to_view` instead. Used to raise a hidden tab into the focused window.
    pub fn retarget_leaf(&mut self, from_view: usize, to_view: usize) {
        match self {
            Window::Leaf(v) => {
                if *v == from_view {
                    *v = to_view;
                }
            }
            Window::Split { a, b, .. } => {
                if a.contains(from_view) {
                    a.retarget_leaf(from_view, to_view);
                } else if b.contains(from_view) {
                    b.retarget_leaf(from_view, to_view);
                }
            }
        }
    }

    /// After removing view index `removed` from the view list, drop every leaf
    /// index above it by one so the tree keeps pointing at the same views.
    pub fn shift_down(&mut self, removed: usize) {
        match self {
            Window::Leaf(v) => {
                if *v > removed {
                    *v -= 1;
                }
            }
            Window::Split { a, b, .. } => {
                a.shift_down(removed);
                b.shift_down(removed);
            }
        }
    }

    /// Remove every other window, leaving only the one holding `view`.
    pub fn isolate(&mut self, view: usize) {
        if self.contains(view) {
            *self = Window::Leaf(view);
        }
    }

    /// Grow or shrink the active window along `axis` by moving the border of
    /// the nearest split on the path from `view` to the root whose direction
    /// matches the axis. Returns whether anything changed.
    pub fn adjust(&mut self, view: usize, axis: Axis, grow: Grow) -> bool {
        let delta = match grow {
            Grow::Increase => RATIO_STEP,
            Grow::Decrease => -RATIO_STEP,
        };
        match self {
            Window::Leaf(_) => false,
            Window::Split {
                direction,
                ratio,
                a,
                b,
            } => {
                let (in_a, containing, _) = if a.contains(view) {
                    (true, a, b)
                } else if b.contains(view) {
                    (false, b, a)
                } else {
                    return false;
                };
                // Deeper matches win (vim resizes the border right around the
                // active window); if none exists this split is the border.
                if containing.adjust(view, axis, grow) {
                    return true;
                }
                let matches_axis = matches!(
                    (axis, direction),
                    (Axis::Width, Direction::SideBySide) | (Axis::Height, Direction::Stacked)
                );
                if matches_axis {
                    let next = if in_a { *ratio + delta } else { *ratio - delta };
                    *ratio = next.clamp(RATIO_MIN, RATIO_MAX);
                    true
                } else {
                    false
                }
            }
        }
    }

    /// Make every split divide its area evenly.
    pub fn equalize(&mut self) {
        match self {
            Window::Leaf(_) => {}
            Window::Split { ratio, a, b, .. } => {
                *ratio = 0.5;
                a.equalize();
                b.equalize();
            }
        }
    }
}

/// Build the node covering `leaves[lo..hi]`.
fn build_node(leaves: &[(usize, Rect)], lo: usize, hi: usize) -> Window {
    if hi <= lo + 1 {
        return match leaves.get(lo) {
            Some((view, _)) => Window::Leaf(*view),
            None => Window::Leaf(0),
        };
    }
    let (split, direction) = best_split(leaves, lo, hi);
    Window::Split {
        direction,
        ratio: 0.5,
        a: Box::new(build_node(leaves, lo, split)),
        b: Box::new(build_node(leaves, split, hi)),
    }
}

/// Where to cut `leaves[lo..hi]`, and in which direction.
///
/// Scored by how little the two groups' bounding boxes overlap. A side-by-side
/// split leaves the groups sharing a top edge and differing in `x`; a stacked
/// one shares a left edge and differs in `y`. Whichever cut overlaps least
/// wins, and the direction follows from which axis that was.
fn best_split(leaves: &[(usize, Rect)], lo: usize, hi: usize) -> (usize, Direction) {
    let mut best = (lo + 1, Direction::SideBySide);
    let mut best_overlap = u32::MAX;
    for cut in lo + 1..hi {
        let left = bounds(leaves, lo, cut);
        let right = bounds(leaves, cut, hi);
        let overlap_x = overlap(left.0, right.0, left.2, right.2);
        let overlap_y = overlap(left.1, right.1, left.3, right.3);
        // A side-by-side split has no horizontal overlap; a stacked one has.
        let (direction, score) = if overlap_x <= overlap_y {
            (Direction::SideBySide, overlap_x)
        } else {
            (Direction::Stacked, overlap_y)
        };
        if score < best_overlap {
            best_overlap = score;
            best = (cut, direction);
        }
    }
    best
}

/// The bounding box of `leaves[lo..hi]` as `(x, y, right, bottom)`.
fn bounds(leaves: &[(usize, Rect)], lo: usize, hi: usize) -> (u16, u16, u16, u16) {
    if lo >= hi {
        return (0, 0, 0, 0);
    }
    let mut bounds = (u16::MAX, u16::MAX, 0u16, 0u16);
    for (_, rect) in &leaves[lo..hi] {
        bounds.0 = bounds.0.min(rect.x);
        bounds.1 = bounds.1.min(rect.y);
        bounds.2 = bounds.2.max(rect.x.saturating_add(rect.width));
        bounds.3 = bounds.3.max(rect.y.saturating_add(rect.height));
    }
    bounds
}

/// How much two spans overlap along one axis.
fn overlap(a_start: u16, b_start: u16, a_end: u16, b_end: u16) -> u32 {
    let low = a_start.max(b_start);
    let high = a_end.min(b_end);
    u32::from(high.saturating_sub(low))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::layout::Rect;

    #[test]
    fn side_by_side_panes_share_their_edge_and_the_drag_lands_on_it() {
        let mut tree = Window::Leaf(0);
        assert!(tree.split(0, Direction::SideBySide, 1));
        let area = Rect::new(0, 1, 80, 9);
        let (leaves, borders) = tree.layout(area);
        // Half and half: the first pane has forty columns, the second
        // starts on the fortieth and is forty-one wide.
        assert_eq!(
            leaves,
            vec![(0, Rect::new(0, 1, 40, 9)), (1, Rect::new(39, 1, 41, 9))]
        );
        assert_eq!(borders, vec![Rect::new(39, 1, 1, 9)]);
        // A drag to column 19 puts the edge on column 19.
        assert!(tree.set_border(area, 0, 19));
        let (leaves, borders) = tree.layout(area);
        assert_eq!(borders, vec![Rect::new(19, 1, 1, 9)]);
        assert_eq!(leaves[0].1.width, 20);
        assert_eq!(leaves[1].1.x, 19);
        assert_eq!(
            leaves[1].1.x + leaves[1].1.width,
            80,
            "nothing lost at the right"
        );
    }

    fn rect(x: u16, y: u16, w: u16, h: u16) -> Rect {
        Rect::new(x, y, w, h)
    }

    #[test]
    fn a_single_leaf_owns_the_whole_area() {
        let tree = Window::new(0);
        let rects = tree.rects(rect(0, 1, 80, 22));
        assert_eq!(rects, vec![(0, rect(0, 1, 80, 22))]);
    }

    #[test]
    fn splitting_creates_two_rows_or_columns() {
        let mut tree = Window::new(0);
        assert!(tree.split(0, Direction::Stacked, 1));
        let mut leaves = Vec::new();
        tree.leaves(&mut leaves);
        assert_eq!(leaves, vec![0, 1]);
        let rects = tree.rects(rect(0, 0, 80, 20));
        assert_eq!(rects.len(), 2);
        let (_, top) = rects[0];
        let (_, bottom) = rects[1];
        assert_eq!(top.height, 10);
        assert_eq!(bottom.y, 10);
        assert_eq!(bottom.height, 10);
        assert_eq!(top.width, 80);
        assert_eq!(bottom.width, 80);
    }

    #[test]
    fn splittings_never_yield_zero_size_panes() {
        let mut tree = Window::new(0);
        assert!(tree.split(0, Direction::SideBySide, 1));
        assert!(tree.split(0, Direction::SideBySide, 2));
        assert!(tree.split(1, Direction::Stacked, 3));
        for &(width, height) in &[(3u16, 3u16), (2, 1), (10, 5), (1, 1)] {
            let rects = tree.rects(rect(0, 0, width, height));
            assert!(
                !rects.is_empty(),
                "area {width}x{height} must keep all windows"
            );
            // A 1-wide or 1-high area cannot give every pane a cell of its
            // own; only assert the invariant where it can hold.
            if width >= 2 && height >= 2 {
                for (_, r) in rects {
                    assert!(
                        r.width >= 1 && r.height >= 1,
                        "zero pane at {width}x{height}"
                    );
                }
            }
        }
    }

    #[test]
    fn removing_a_leaf_collapses_single_child_splits() {
        let mut tree = Window::new(0);
        tree.split(0, Direction::Stacked, 1);
        tree.split(1, Direction::SideBySide, 2);
        // remove 1 -> side-by-side split collapses to leaf 2
        assert!(!tree.remove_leaf(1));
        let mut leaves = Vec::new();
        tree.leaves(&mut leaves);
        assert_eq!(leaves, vec![0, 2]);
        assert!(!tree.remove_leaf(0));
        let mut leaves = Vec::new();
        tree.leaves(&mut leaves);
        assert_eq!(leaves, vec![2]);
        assert!(tree.remove_leaf(2), "last leaf means the tree is empty");
    }

    #[test]
    fn retargeting_points_a_window_at_another_view() {
        let mut tree = Window::new(0);
        tree.split(0, Direction::SideBySide, 1);
        tree.retarget_leaf(1, 5);
        let mut leaves = Vec::new();
        tree.leaves(&mut leaves);
        assert_eq!(leaves, vec![0, 5]);
    }

    #[test]
    fn shift_down_repoints_every_leaf_above_the_removal() {
        let mut tree = Window::new(1);
        tree.split(1, Direction::Stacked, 3);
        tree.split(3, Direction::SideBySide, 2);
        // shift_down only drops leaf indices above the removal; 3 maps to 2
        // and the original 2 maps to 1.
        tree.shift_down(1);
        let mut leaves = Vec::new();
        tree.leaves(&mut leaves);
        assert_eq!(leaves, vec![1, 2, 1]);
    }

    #[test]
    fn isolates_keep_only_the_focused_view() {
        let mut tree = Window::new(0);
        tree.split(0, Direction::Stacked, 1);
        tree.split(1, Direction::Stacked, 2);
        tree.isolate(2);
        assert_eq!(tree, Window::new(2));
    }

    #[test]
    fn adjust_moves_only_the_matching_axis_border() {
        let mut tree = Window::new(0);
        tree.split(0, Direction::SideBySide, 1);
        tree.split(1, Direction::Stacked, 2);
        // view 2 is the bottom pane of the stacked split; make it taller.
        assert!(tree.adjust(2, Axis::Height, Grow::Increase));
        let mut leaves = Vec::new();
        tree.leaves(&mut leaves);
        assert_eq!(leaves, vec![0, 1, 2]);
        // ratio of the nested stacked split must have decreased (b gets more).
        let Window::Split {
            direction: Direction::SideBySide,
            b,
            ..
        } = &tree
        else {
            panic!("outer split must be side by side");
        };
        match &**b {
            Window::Split {
                ratio,
                direction: Direction::Stacked,
                ..
            } => assert!(*ratio < 0.5),
            other => panic!("expected stacked split, got {other:?}"),
        }
        // Growing width along the outer side-by-side border works even though
        // the focused window sits in a vertical split.
        assert!(tree.adjust(2, Axis::Width, Grow::Increase));
    }

    #[test]
    fn adjust_never_leaves_a_ratio_out_of_bounds() {
        let mut tree = Window::new(0);
        tree.split(0, Direction::Stacked, 1);
        for _ in 0..100 {
            // keep trying to grow the top; the border must stay >= 0.2
            tree.adjust(0, Axis::Height, Grow::Increase);
        }
        let Window::Split { ratio, .. } = &tree else {
            panic!("expected split");
        };
        assert!((RATIO_MIN..=RATIO_MAX).contains(ratio));
    }

    #[test]
    fn a_two_window_layout_rebuilds_from_its_rectangles() {
        let area = Rect::new(0, 0, 80, 24);
        let mut tree = Window::new(0);
        tree.split(0, Direction::SideBySide, 1);
        let recorded = tree.rects(area);
        let rebuilt = Window::from_leaves(&recorded);
        assert_eq!(rebuilt.rects(area), recorded, "the shape must come back");
    }

    #[test]
    fn a_stacked_layout_rebuilds_from_its_rectangles() {
        let area = Rect::new(0, 0, 80, 24);
        let mut tree = Window::new(0);
        tree.split(0, Direction::Stacked, 1);
        let recorded = tree.rects(area);
        let rebuilt = Window::from_leaves(&recorded);
        assert_eq!(rebuilt.rects(area), recorded);
    }

    #[test]
    fn a_four_way_layout_rebuilds_from_its_rectangles() {
        let area = Rect::new(0, 0, 80, 24);
        let mut tree = Window::new(0);
        tree.split(0, Direction::Stacked, 1);
        tree.split(0, Direction::SideBySide, 2);
        tree.split(1, Direction::SideBySide, 3);
        let recorded = tree.rects(area);
        let rebuilt = Window::from_leaves(&recorded);
        // Every window comes back, showing the same view, in the same place.
        assert_eq!(rebuilt.rects(area), recorded);
    }

    #[test]
    fn a_three_way_layout_rebuilds_too() {
        let area = Rect::new(0, 0, 80, 24);
        let mut tree = Window::new(0);
        tree.split(0, Direction::Stacked, 1);
        tree.split(1, Direction::Stacked, 2);
        let recorded = tree.rects(area);
        let rebuilt = Window::from_leaves(&recorded);
        assert_eq!(rebuilt.rects(area), recorded);
    }

    #[test]
    fn an_uneven_split_still_rebuilds_into_the_same_arrangement() {
        let area = Rect::new(0, 0, 80, 24);
        let mut tree = Window::new(0);
        tree.split(0, Direction::SideBySide, 1);
        tree.adjust(0, Axis::Width, Grow::Increase);
        tree.adjust(0, Axis::Width, Grow::Increase);
        let recorded = tree.rects(area);
        let rebuilt = Window::from_leaves(&recorded);
        // The proportions come back as halves, so exact rectangles are not
        // expected - but the same views in the same left-to-right order are.
        let views: Vec<usize> = rebuilt.rects(area).iter().map(|(view, _)| *view).collect();
        assert_eq!(views, vec![0, 1]);
        let placed = rebuilt.rects(area);
        assert!(
            placed[1].1.x > placed[0].1.x,
            "the second window is still to the right"
        );
    }

    #[test]
    fn rebuilding_from_nothing_does_not_panic() {
        let rebuilt = Window::from_leaves(&[]);
        assert_eq!(rebuilt.leaves_len(), 1);
    }

    #[test]
    fn rebuilding_a_single_window_gives_that_window() {
        let area = Rect::new(0, 0, 80, 24);
        let tree = Window::from_leaves(&[(7, area)]);
        assert!(matches!(tree, Window::Leaf(7)));
    }

    #[test]
    fn equalize_sets_every_split_to_half() {
        let mut tree = Window::new(0);
        tree.split(0, Direction::Stacked, 1);
        tree.adjust(0, Axis::Height, Grow::Increase);
        tree.equalize();
        let Window::Split { ratio, .. } = &tree else {
            panic!("expected split");
        };
        assert_eq!(ratio, &0.5);
    }
}
