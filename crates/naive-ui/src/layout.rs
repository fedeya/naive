use taffy::TaffyError;
use taffy::prelude::*;

pub use naive_client::Bounds;

pub enum View<T> {
    Row(Vec<Node<T>>),
    Column(Vec<Node<T>>),
    /// A border of one cell around the child. It comes before the views inside.
    Frame(T, Box<Node<T>>),
    Leaf(T),
}

pub struct Node<T> {
    pub width: Option<u16>,
    pub height: Option<u16>,
    pub view: View<T>,
}

impl<T> Node<T> {
    /// Resolve the complete tree before handing any rectangles to a frontend.
    pub fn layout(self, width: u16, height: u16) -> Result<Vec<(T, Bounds)>, TaffyError> {
        self.layout_measured(width, height, |_, _| None)
    }

    /// A column child can request its content height once the actual width is known.
    pub fn layout_measured(
        self,
        width: u16,
        height: u16,
        measure: impl Fn(&T, u16) -> Option<u16>,
    ) -> Result<Vec<(T, Bounds)>, TaffyError> {
        let mut tree = TaffyTree::<()>::new();
        let mut leaves = Vec::new();
        let root = Self {
            width: Some(width),
            height: Some(height),
            ..self
        }
        .build(&mut tree, &mut leaves, true)?;
        let space = Size {
            width: AvailableSpace::Definite(width.into()),
            height: AvailableSpace::Definite(height.into()),
        };
        tree.compute_layout(root, space)?;
        let mut resized = false;
        for (leaf, id) in &leaves {
            let Some(parent) = tree.parent(*id) else {
                continue;
            };
            if tree.style(parent)?.flex_direction != FlexDirection::Column {
                continue;
            }
            let size = tree.layout(*id)?.size;
            if let Some(rows) = measure(leaf, size.width as u16)
                && rows != size.height as u16
            {
                let mut style = tree.style(*id)?.clone();
                style.size.height = length(f32::from(rows));
                style.flex_basis = style.size.height;
                style.flex_grow = 0.;
                tree.set_style(*id, style)?;
                resized = true;
            }
        }
        if resized {
            tree.compute_layout(root, space)?;
        }
        leaves
            .into_iter()
            .map(|(value, id)| {
                let layout = tree.layout(id)?;
                let mut location = layout.location;
                let mut parent = tree.parent(id);
                while let Some(p) = parent {
                    location.x += tree.layout(p)?.location.x;
                    location.y += tree.layout(p)?.location.y;
                    parent = tree.parent(p);
                }
                Ok((
                    value,
                    Bounds {
                        x: location.x as u16,
                        y: location.y as u16,
                        width: layout.size.width as u16,
                        height: layout.size.height as u16,
                    },
                ))
            })
            .collect()
    }

    fn build(
        self,
        tree: &mut TaffyTree<()>,
        leaves: &mut Vec<(T, NodeId)>,
        horizontal: bool,
    ) -> Result<NodeId, TaffyError> {
        let fixed = if horizontal { self.width } else { self.height };
        let dim = |value: Option<u16>| value.map_or(Dimension::AUTO, |n| length(f32::from(n)));
        let row = matches!(self.view, View::Row(_));
        let border = f32::from(u8::from(matches!(self.view, View::Frame(..))));
        let style = Style {
            border: Rect::length(border),
            size: Size {
                width: dim(self.width),
                height: dim(self.height),
            },
            min_size: Size {
                width: length(0.),
                height: length(0.),
            },
            flex_direction: if row {
                FlexDirection::Row
            } else {
                FlexDirection::Column
            },
            flex_grow: if fixed.is_none() { 1. } else { 0. },
            flex_basis: fixed.map_or(length(0.), |n| length(f32::from(n))),
            ..Default::default()
        };
        match self.view {
            View::Leaf(value) => {
                let id = tree.new_leaf(style)?;
                leaves.push((value, id));
                Ok(id)
            }
            View::Frame(value, child) => {
                let position = leaves.len();
                let child = child.build(tree, leaves, false)?;
                let id = tree.new_with_children(style, &[child])?;
                leaves.insert(position, (value, id));
                Ok(id)
            }
            View::Row(children) | View::Column(children) => {
                let nodes = children
                    .into_iter()
                    .map(|child| child.build(tree, leaves, row))
                    .collect::<Result<Vec<_>, _>>()?;
                tree.new_with_children(style, &nodes)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_flexible_panes_share_edges_at_odd_sizes() {
        let node = |view| Node {
            width: None,
            height: None,
            view,
        };
        for width in [73, 98, 121] {
            let mut rail = node(View::Leaf("left"));
            rail.width = Some(29);
            let right = node(View::Column(vec![
                node(View::Leaf("top")),
                node(View::Leaf("bottom")),
            ]));
            let areas = node(View::Row(vec![rail, right]))
                .layout(width, 17)
                .unwrap();
            let [(_, left), (_, top), (_, bottom)] = areas[..] else {
                panic!("expected three panes")
            };
            assert_eq!(left.width, 29);
            assert_eq!(left.x + left.width, top.x);
            assert_eq!(top.x, bottom.x);
            assert_eq!(top.x + top.width, width);
            assert_eq!(top.y + top.height, bottom.y);
            assert_eq!(bottom.y + bottom.height, 17);
        }
    }

    #[test]
    fn frames_come_before_their_contents_and_reserve_the_border() {
        let node = |height, view| Node {
            width: None,
            height,
            view,
        };
        let body = View::Column(vec![
            node(Some(1), View::Leaf("filter")),
            node(None, View::Leaf("results")),
        ]);
        let areas = node(None, View::Frame("frame", Box::new(node(None, body))))
            .layout(30, 12)
            .unwrap();
        let area = |x, y, width, height| Bounds {
            x,
            y,
            width,
            height,
        };
        assert_eq!(
            areas,
            [
                ("frame", area(0, 0, 30, 12)),
                ("filter", area(1, 1, 28, 1)),
                ("results", area(1, 2, 28, 9)),
            ]
        );
    }
}
