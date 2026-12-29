//! The Schema Diagram area: a full-panel graph of the database's tables and
//! their foreign-key links.
//!
//! Every table is a card listing its columns with their types and PK/FK
//! marks; edges run from a foreign-key column row to the referenced
//! primary-key row. The canvas pans by dragging the background, zooms with
//! a pinch, modifier-wheel or the toolbar buttons, and fits
//! the whole graph with one action. Table cards drag to reposition; a click
//! on a card opens its data. Arrange returns every table to the grid.
//!
//! ```text
//! .sq-area.sq-diagram
//!   .sq-dg-bar     [fit] [−] [+] │ [arrange]
//!   .sq-dg-canvas  the pan/zoom viewport (tabindex; keys: + − 0, arrows pan)
//!     .sq-dg-world transform: translate(pan) scale(zoom)
//!       <svg class="sq-dg-edges">  one <path> per foreign key
//!       .sq-dg-table  absolutely positioned cards
//!         .sq-dg-t-head   table name
//!         .sq-dg-t-row    column name · type · PK/FK marks
//!   .sq-dg-empty   calm empty state when the schema has no tables
//! ```
//!
//! The model ([`model`]) extracts tables, columns and links from the
//! schema and provides the initial table layout.
//!
//! The camera is a [`Camera`] shared with the disassembler's graph: page
//! (world) coordinates map to view (viewport) coordinates through
//! `view = (page − origin) · zoom`. Toolbar camera moves glide on the
//! document's clock. Tabbing to a table header pans the camera to reveal it.

mod model;

use stencil_canvas::{
	camera::{self, Camera, MIN_ZOOM, Motion, Room},
	geom::DRect,
};
use stencil_db::sqlite::{ObjectId, schema::Schema};
use stencil_hash::HashMap;
use stencil_i18n::tr;
use stencil_math::{DVec2, Vec2};
use stencil_ui::{
	Document, EventKind, Key, Modifiers, NodeId, PointerButton, RetainedComponent, Tag, Zoom,
	css::{Length, Property, Transform},
	ui,
};
use tern_icons::Icon;

use self::model::{Diagram, HEADER_HEIGHT, Link, ROW_HEIGHT, TABLE_WIDTH};
use super::SqliteView;
use crate::view::Tern;

/// The largest zoom (250%).
const MAX_ZOOM: f64 = 2.5;
/// Pointer travel (px) before a press becomes a drag.
const DRAG_THRESHOLD: f32 = 4.0;
/// Padding around the content when fitting, in viewport px.
const FIT_MARGIN: f64 = 48.0;
/// One arrow-key pan step, in viewport px.
const PAN_STEP: f64 = 60.0;
/// Wheel zoom speed for precise (trackpad) deltas, per px.
const WHEEL_ZOOM_PRECISE: f64 = 0.005;
/// Wheel zoom speed for mouse-wheel notches, per px.
const WHEEL_ZOOM_NOTCH: f64 = 0.0025;

/// An action from the toolbar buttons.
#[derive(Clone, Debug)]
enum DiagramAct {
	/// Fit the whole graph in the viewport.
	Fit,
	/// Zoom in one step about the viewport centre.
	ZoomIn,
	/// Zoom out one step about the viewport centre.
	ZoomOut,
	/// Return every table to the grid layout and fit.
	Arrange,
	Open(ObjectId),
}

/// A camera key the canvas takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DiagramKey {
	ZoomIn,
	ZoomOut,
	Fit,
	PanLeft,
	PanRight,
	PanUp,
	PanDown,
}

/// What a drag on the canvas is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DragKind {
	/// Panning the background.
	Pan,
	/// Dragging the table at this index.
	Table(usize),
}

/// A drag in progress.
#[derive(Clone, Copy, Debug)]
struct Drag {
	kind:    DragKind,
	start_x: f32,
	start_y: f32,
	/// The camera origin when the drag started (page coordinates).
	origin:  DVec2,
	/// The zoom factor when the drag started.
	zoom:    f64,
	/// The table's position when the drag started.
	table_x: f32,
	table_y: f32,
	/// Whether the pointer has moved past the threshold.
	moved:   bool,
}

/// One column row's render props.
#[derive(Clone, Debug, PartialEq)]
struct ColumnProps {
	name:    String,
	ty:      String,
	primary: bool,
	foreign: bool,
}

/// One table card's render props.
#[derive(Clone, Debug, PartialEq)]
struct TableProps {
	id:      ObjectId,
	name:    String,
	height:  f32,
	columns: Vec<ColumnProps>,
}

/// The diagram pane's render props.
#[derive(Clone, Debug, Default, PartialEq)]
struct DiagramProps {
	tables: Vec<TableProps>,
	edges:  usize,
	empty:  bool,
}

/// The retained diagram pane.
struct DiagramPane;

/// The pane's mutable state.
struct DiagramPaneState {
	props:      DiagramProps,
	canvas:     NodeId,
	world:      NodeId,
	/// The table card nodes, in table order.
	cards:      Vec<NodeId>,
	/// The edge path nodes, aligned with the diagram's links.
	edge_paths: Vec<NodeId>,
}

impl RetainedComponent for DiagramPane {
	type Action = DiagramAct;
	type Props<'a> = DiagramProps;
	type State = DiagramPaneState;

	fn mount(doc: &mut Document, parent: NodeId, props: Self::Props<'_>) -> (NodeId, Self::State) {
		let root = doc.create(Tag::Section);
		doc.add_class(root, "sq-area");
		doc.add_class(root, "sq-diagram");
		doc.set_attr(root, "aria-label", tr!("sqlite.diagram.title"));
		doc.append(parent, root);
		(root, DiagramPaneState {
			props,
			canvas: NodeId::default(),
			world: NodeId::default(),
			cards: Vec::new(),
			edge_paths: Vec::new(),
		})
	}

	fn patch(_doc: &mut Document, _root: NodeId, state: &mut Self::State, props: Self::Props<'_>) {
		state.props = props;
	}

	fn render(doc: &mut Document, root: NodeId, state: &mut Self::State) {
		let p = state.props.clone();
		let mut canvas = NodeId::default();
		let mut world = NodeId::default();

		ui!(patch doc, root =>
			<section class="sq-area sq-diagram" aria-label={tr!("sqlite.diagram.title")}>
				<div class="sq-dg-bar sq-hbs" role="toolbar" aria-label={tr!("sqlite.diagram.title")}>
					<button class="icon-btn sq-hb" title={tr!("sqlite.diagram.fit")}
						aria-label={tr!("sqlite.diagram.fit")}
						on:click={DiagramAct::Fit}>
						<i:fit/>
					</button>
					<button class="icon-btn sq-hb" title={tr!("sqlite.diagram.zoom_out")}
						aria-label={tr!("sqlite.diagram.zoom_out")}
						on:click={DiagramAct::ZoomOut}>
						<i:zoom-out/>
					</button>
					<button class="icon-btn sq-hb" title={tr!("sqlite.diagram.zoom_in")}
						aria-label={tr!("sqlite.diagram.zoom_in")}
						on:click={DiagramAct::ZoomIn}>
						<i:zoom-in/>
					</button>
					<span class="sq-div"/>
					<button class="icon-btn sq-hb" title={tr!("sqlite.diagram.arrange")}
						aria-label={tr!("sqlite.diagram.arrange")}
						on:click={DiagramAct::Arrange}>
						<i:grid/>
					</button>
				</div>
				<div ref={&mut canvas} class="sq-dg-canvas" tabindex="0" role="application"
					aria-label={tr!("sqlite.diagram.title")}>
					<div ref={&mut world} class="sq-dg-world">
						<svg class="sq-dg-edges" aria-hidden="true">
							for i in 0..p.edges, key = i {
								<path class="sq-dg-edge"/>
							}
						</svg>
						for table in p.tables, key = table.id.clone() {
							<div class="sq-dg-table"
								style:--tw={TABLE_WIDTH}
								style:--hh={HEADER_HEIGHT}
								style:--rh={ROW_HEIGHT}
								style:--th={table.height}>
								<button class="sq-dg-t-head" on:click={move |doc, ev| {
									// Pointer activation is handled when the canvas drag ends.
									if ev.clicks == 0 {
										doc.emit(ev.current, DiagramAct::Open(table.id.clone()));
									}
								}}>
									<i:table/>
									<span class="sq-dg-t-name">{table.name.clone()}</span>
								</button>
								<div class="sq-dg-t-body">
									for col in &table.columns, key = col.name.clone() {
										<div class="sq-dg-t-row">
											<span class="sq-dg-t-marks">
												if col.primary {
													<i:key class="sq-dg-pk"/>
												}
												if col.foreign {
													<i:link class="sq-dg-fk"/>
												}
											</span>
											<span class="sq-dg-t-col">{col.name.clone()}</span>
											<span class="sq-dg-t-ty">{col.ty.clone()}</span>
										</div>
									}
								</div>
							</div>
						}
					</div>
				</div>
				if p.empty {
					<div class="sq-dg-empty">
						<i:database class="sq-dg-empty-icon"/>
						<div class="sq-dg-empty-t">{tr!("sqlite.diagram.empty")}</div>
					</div>
				}
		</section>
		);

		state.canvas = canvas;
		state.world = world;

		// The nodes the in-place drag updates write through: the world's
		// children are the edge svg, then one card per table in table order;
		// the svg's children are one path per link, in link order.
		let mut cards = Vec::new();
		let mut edge_paths = Vec::new();
		if world != NodeId::default() {
			for &child in doc.children(world) {
				if doc.has_class(child, "sq-dg-edges") {
					edge_paths.extend_from_slice(doc.children(child));
				} else if doc.has_class(child, "sq-dg-table") {
					cards.push(child);
				}
			}
		}
		state.cards = cards;
		state.edge_paths = edge_paths;
	}
}

/// The diagram view: the pane plus the camera and drag state that survives
/// syncs.
pub(super) struct DiagramView {
	/// The pane's root node.
	pub(super) root: NodeId,
	/// The block this view belongs to.
	id:              u64,
	/// The canvas node, for measuring the viewport and wiring events.
	canvas:          NodeId,
	/// The world node, for setting the transform.
	world:           NodeId,
	/// The camera: page (world) coordinates mapped to view (viewport) px.
	camera:          Camera,
	flight:          Option<(Motion, Camera)>,
	/// The table card nodes, in table order, for in-place drag updates.
	cards:           Vec<NodeId>,
	/// The edge path nodes, aligned with the diagram's links.
	edge_paths:      Vec<NodeId>,
	/// Each table's incoming and outgoing link indices.
	card_links:      Vec<Vec<usize>>,
	/// The table positions in world coordinates.
	positions:       Vec<(f32, f32)>,
	/// Each table's height in world coordinates.
	heights:         Vec<f32>,
	/// Whether the positions came from the user dragging (vs the grid).
	custom:          bool,
	/// The drag in progress.
	drag:            Option<Drag>,
	/// The schema sequence this view was last synced with.
	schema_seq:      Option<u64>,
	/// The graph built from that schema.
	diagram:         Option<Diagram>,
	/// Whether the camera has been fitted at least once.
	fitted:          bool,
}

/// Mounts block `id`'s diagram into `parent`.
pub(super) fn mount(ui: &mut Document, parent: NodeId, id: u64) -> DiagramView {
	let props = DiagramProps::default();
	let root = ui.mount_component::<DiagramPane>(parent, props);
	let state = ui.component_state::<DiagramPane>(root);
	let (canvas, world, cards, edge_paths) = state.map_or_else(Default::default, |s| {
		(s.canvas, s.world, s.cards.clone(), s.edge_paths.clone())
	});

	ui.on_action(root, move |doc, act: &DiagramAct| {
		let act = act.clone();
		crate::view::defer(doc, move |app| handle_action(app, id, &act));
		true
	});

	if canvas != NodeId::default() {
		wire_canvas(ui, canvas, id);
	}

	DiagramView {
		root,
		id,
		canvas,
		world,
		camera: Camera::default(),
		flight: None,
		cards,
		edge_paths,
		card_links: Vec::new(),
		positions: Vec::new(),
		heights: Vec::new(),
		custom: false,
		drag: None,
		schema_seq: None,
		diagram: None,
		fitted: false,
	}
}

/// Wires the canvas pointer, wheel, key and focus events.
fn wire_canvas(ui: &mut Document, canvas: NodeId, id: u64) {
	ui.on(canvas, EventKind::PointerDown, move |doc, ev| {
		if ev.button != PointerButton::Primary || !ev.pointer.primary {
			return;
		}
		let (x, y) = (ev.x, ev.y);
		let card = doc.closest(ev.target, ".sq-dg-table");
		doc.focus(canvas);
		doc.set_pointer_capture(canvas);
		ev.prevent();
		crate::view::defer(doc, move |app| canvas_down(app, id, x, y, card));
	});
	ui.on(canvas, EventKind::PointerMove, move |doc, ev| {
		if !ev.pointer.primary {
			return;
		}
		let (x, y) = (ev.x, ev.y);
		crate::view::defer(doc, move |app| canvas_move(app, id, x, y));
	});
	ui.on(canvas, EventKind::PointerUp, move |doc, ev| {
		if ev.pointer.primary {
			crate::view::defer(doc, move |app| canvas_up(app, id));
		}
	});
	ui.on(canvas, EventKind::PointerCancel, move |doc, _| {
		crate::view::defer(doc, move |app| canvas_cancel(app, id));
	});
	ui.on(canvas, EventKind::Wheel, move |doc, ev| {
		let (x, y, delta, precise, mods) = (ev.x, ev.y, ev.delta, ev.precise, ev.mods);
		ev.prevent();
		crate::view::defer(doc, move |app| canvas_wheel(app, id, x, y, delta, precise, mods));
	});
	ui.on(canvas, EventKind::Magnify, move |doc, ev| {
		let (x, y, scale) = (ev.x, ev.y, ev.scale);
		ev.prevent();
		crate::view::defer(doc, move |app| {
			canvas_cancel(app, id);
			zoom_at_pointer(app, id, x, y, f64::from(scale));
		});
	});
	ui.on(canvas, EventKind::KeyDown, move |doc, ev| {
		if ev.mods.primary || ev.mods.secondary || ev.mods.alt {
			return;
		}
		let Some(key) = ev.key else { return };
		let diagram_key = match key {
			Key::Char('+' | '=') => DiagramKey::ZoomIn,
			Key::Char('-') => DiagramKey::ZoomOut,
			Key::Char('0') => DiagramKey::Fit,
			Key::Left => DiagramKey::PanLeft,
			Key::Right => DiagramKey::PanRight,
			Key::Up => DiagramKey::PanUp,
			Key::Down => DiagramKey::PanDown,
			_ => return,
		};
		ev.prevent();
		crate::view::defer(doc, move |app| canvas_key(app, id, diagram_key));
	});
	// When a table header gains keyboard focus, reveal it: pan the camera so
	// the focused card is visible inside the canvas's overflow clip.
	ui.on(canvas, EventKind::FocusIn, move |doc, ev| {
		let target = ev.target;
		if doc.closest(target, ".sq-dg-t-head").is_none() {
			return;
		}
		crate::view::defer(doc, move |app| reveal_focused(app, id, target));
	});
}

/// Brings the diagram up to date with the view's schema.
pub(super) fn sync(ui: &mut Document, view: &mut DiagramView, schema: &Schema, schema_seq: u64) {
	if view.schema_seq == Some(schema_seq) {
		return;
	}
	view.schema_seq = Some(schema_seq);
	view.drag = None;

	let diagram = Diagram::from_schema(schema);
	let empty = diagram.tables.is_empty();
	view.heights = diagram
		.tables
		.iter()
		.map(|table| HEADER_HEIGHT + table.columns.len() as f32 * ROW_HEIGHT)
		.collect();
	view.positions = reconcile_layout(view, &diagram);
	view.card_links = vec![Vec::new(); diagram.tables.len()];
	for (i, link) in diagram.links.iter().enumerate() {
		view.card_links[link.from].push(i);
		if link.to != link.from {
			view.card_links[link.to].push(i);
		}
	}
	view.diagram = Some(diagram);

	ui.patch_component::<DiagramPane>(view.root, diagram_props(view));

	if let Some(state) = ui.component_state::<DiagramPane>(view.root) {
		view.canvas = state.canvas;
		view.world = state.world;
		view.cards = state.cards.clone();
		view.edge_paths = state.edge_paths.clone();
	}

	write_layout(ui, view);
	apply_camera(ui, view);

	if empty {
		view.fitted = false;
		view.flight = None;
	} else if !view.fitted && view.canvas != NodeId::default() {
		view.fitted = true;
		let canvas = view.canvas;
		let id = view.id;
		ui.after_layout(canvas, move |doc| {
			crate::view::defer(doc, move |app| fit(app, id, false));
		});
	}
}

/// Keeps existing cards in place once the user has arranged the diagram.
/// New cards start in their grid slots, or below the layout if the slot is
/// occupied.
fn reconcile_layout(view: &mut DiagramView, diagram: &Diagram) -> Vec<(f32, f32)> {
	let layout = diagram.layout();
	let Some(previous) = view.diagram.as_ref().filter(|_| view.custom) else {
		return layout;
	};
	let by_id: HashMap<_, _> = previous
		.tables
		.iter()
		.map(|table| &table.id)
		.zip(view.positions.iter().copied())
		.collect();
	let mut retained: Vec<_> = diagram
		.tables
		.iter()
		.map(|t| by_id.get(&t.id).copied())
		.collect();
	view.custom = retained.iter().any(Option::is_some);
	if !view.custom {
		return layout;
	}
	for (i, (x, y)) in layout.into_iter().enumerate() {
		if retained[i].is_some() {
			continue;
		}
		let height = view.heights[i];
		let occupied = retained
			.iter()
			.zip(&view.heights)
			.any(|(position, &other_height)| {
				position.is_some_and(|(other_x, other_y)| {
					(x - other_x).abs() < TABLE_WIDTH
						&& y < other_y + other_height
						&& other_y < y + height
				})
			});
		let placed_y = if occupied {
			retained
				.iter()
				.zip(&view.heights)
				.filter_map(|(position, &h)| position.map(|(_, top)| top + h))
				.fold(y, f32::max)
				+ ROW_HEIGHT
		} else {
			y
		};
		retained[i] = Some((x, placed_y));
	}
	retained.into_iter().flatten().collect()
}

/// Builds the structural render props, independent of the cards' positions.
fn diagram_props(view: &DiagramView) -> DiagramProps {
	let Some(diagram) = &view.diagram else {
		return DiagramProps::default();
	};
	let tables = diagram
		.tables
		.iter()
		.enumerate()
		.map(|(i, table)| TableProps {
			id:      table.id.clone(),
			name:    if table.id.schema == "main" {
				table.id.name.clone()
			} else {
				table.id.to_string()
			},
			height:  view.heights.get(i).copied().unwrap_or(HEADER_HEIGHT),
			columns: table
				.columns
				.iter()
				.map(|c| ColumnProps {
					name:    c.name.clone(),
					ty:      c.ty.clone(),
					primary: c.primary,
					foreign: c.foreign,
				})
				.collect(),
		})
		.collect();
	DiagramProps { tables, edges: diagram.links.len(), empty: diagram.tables.is_empty() }
}

/// Builds the SVG path data for one foreign-key link, empty when either
/// table has no position.
fn link_path(link: &Link, positions: &[(f32, f32)]) -> String {
	use std::fmt::Write as _;

	let Some(&(fx, fy)) = positions.get(link.from) else {
		return String::new();
	};
	let Some(&(tx, ty)) = positions.get(link.to) else {
		return String::new();
	};

	let from_y = fy + HEADER_HEIGHT + link.from_column as f32 * ROW_HEIGHT + ROW_HEIGHT / 2.0;
	let to_y = match link.to_column {
		Some(col) => ty + HEADER_HEIGHT + col as f32 * ROW_HEIGHT + ROW_HEIGHT / 2.0,
		None => ty + HEADER_HEIGHT / 2.0,
	};
	let (from_x, to_x, direction) = if link.from == link.to {
		(fx + TABLE_WIDTH, tx + TABLE_WIDTH, 1.0)
	} else if tx >= fx {
		(fx + TABLE_WIDTH, tx, 1.0)
	} else {
		(fx, tx + TABLE_WIDTH, -1.0)
	};
	let dx = (to_x - from_x).abs().max(48.0) * 0.5 * direction;
	let target_control = if link.from == link.to {
		to_x + dx
	} else {
		to_x - dx
	};
	let mut d = String::new();
	let _ = write!(
		d,
		"M {} {} C {} {}, {} {}, {} {} ",
		from_x,
		from_y,
		from_x + dx,
		from_y,
		target_control,
		to_y,
		to_x,
		to_y,
	);
	d
}

/// The CSS transform for `camera`: `translate(-origin · zoom) scale(zoom)`,
/// matching `view = (page − origin) · zoom` with `transform-origin: 0 0`.
fn camera_transform(camera: &Camera) -> Transform {
	let tx = (-camera.origin.x * camera.zoom) as f32;
	let ty = (-camera.origin.y * camera.zoom) as f32;
	Transform::from([
		Transform::translate(Length::Px(tx), Length::Px(ty)),
		Transform::scale(camera.zoom as f32),
	])
}

/// Applies the current camera to the retained world node.
fn apply_camera(ui: &mut Document, view: &DiagramView) {
	if view.world == NodeId::default() {
		return;
	}
	ui.style(view.world)
		.set(Property::Transform, camera_transform(&view.camera));
}

fn move_camera(ui: &mut Document, view: &mut DiagramView, target: Camera, animated: bool) {
	if animated && target != view.camera {
		let mut motion = Motion::default();
		motion.fly(&view.camera, target, false, ui.now, &Room::default());
		view.flight = Some((motion, target));
		ui.wake_at(ui.now);
	} else {
		view.flight = None;
		view.camera = target;
		apply_camera(ui, view);
	}
}

pub(super) fn tick(app: &mut Tern, id: u64) -> bool {
	let Some(sqlite) = app.stage.registered_mut::<SqliteView>(id) else {
		return false;
	};
	let view = &mut sqlite.diagram;
	let Some((motion, _)) = &mut view.flight else {
		return false;
	};
	let moving = motion.tick(&mut view.camera, app.ui.now, &Room::default());
	if !moving {
		view.flight = None;
	}
	apply_camera(&mut app.ui, view);
	moving
}

/// Canvas-local coordinates of a pointer event. The hit test already laid
/// out the viewport, so a drag needn't flush pending card and edge writes.
fn canvas_local(ui: &Document, canvas: NodeId, x: f32, y: f32) -> Option<Vec2> {
	if canvas == NodeId::default() {
		return None;
	}
	let rect = ui.rect_now(canvas).raw();
	let z = Zoom::new(ui.node(canvas).style().computed.zoom()).at_least(f32::EPSILON);
	Some((Vec2::new(x, y) - rect.origin()).map(|v| z.local(v)))
}

/// Handles a toolbar action.
fn handle_action(app: &mut Tern, id: u64, act: &DiagramAct) {
	match act {
		DiagramAct::Fit => fit(app, id, true),
		DiagramAct::ZoomIn => zoom_step(app, id, 1.25, true),
		DiagramAct::ZoomOut => zoom_step(app, id, 0.8, true),
		DiagramAct::Open(table) => super::open_diagram_table(app, id, table),
		DiagramAct::Arrange => arrange(app, id),
	}
}

/// Fits the whole graph in the viewport.
fn fit(app: &mut Tern, id: u64, animated: bool) {
	let Some(sqlite) = app.stage.registered_mut::<SqliteView>(id) else {
		return;
	};
	let view = &mut sqlite.diagram;
	let canvas = view.canvas;
	if canvas == NodeId::default() || view.positions.is_empty() {
		return;
	}
	let rect = app.ui.rect(canvas).raw();
	let z = app.ui.zoom_of(canvas);
	let size = DVec2::new(f64::from(z.local(rect.w)), f64::from(z.local(rect.h)));
	if size.min_element() <= 0.0 {
		return;
	}

	let mut lo = DVec2::splat(f64::INFINITY);
	let mut hi = DVec2::splat(f64::NEG_INFINITY);
	for (&(x, y), &height) in view.positions.iter().zip(&view.heights) {
		let origin = DVec2::new(f64::from(x), f64::from(y));
		lo = lo.min(origin);
		hi = hi.max(origin + DVec2::new(f64::from(TABLE_WIDTH), f64::from(height)));
	}
	let bounds = DRect::from_origin_size(lo, (hi - lo).into());
	let target = camera::fit(bounds, size, FIT_MARGIN.min(size.min_element() / 8.0), 1.25);

	move_camera(&mut app.ui, view, target, animated);
}

/// Zooms by `factor` about the viewport centre.
fn zoom_step(app: &mut Tern, id: u64, factor: f64, animated: bool) {
	let Some(sqlite) = app.stage.registered_mut::<SqliteView>(id) else {
		return;
	};
	let view = &mut sqlite.diagram;
	let canvas = view.canvas;
	if canvas == NodeId::default() {
		return;
	}
	let rect = app.ui.rect(canvas).raw();
	let z = app.ui.zoom_of(canvas);
	let center = DVec2::new(f64::from(z.local(rect.w / 2.0)), f64::from(z.local(rect.h / 2.0)));
	let from = if animated {
		view.flight.as_ref().map_or(view.camera, |(_, to)| *to)
	} else {
		view.camera
	};
	let new_zoom = (from.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
	if new_zoom == from.zoom {
		return;
	}
	move_camera(&mut app.ui, view, from.zoomed_about(center, new_zoom), animated);
}

/// Returns every table to the grid layout and fits.
fn arrange(app: &mut Tern, id: u64) {
	let Some(sqlite) = app.stage.registered_mut::<SqliteView>(id) else {
		return;
	};
	let view = &mut sqlite.diagram;
	let Some(diagram) = &view.diagram else {
		return;
	};
	view.positions = diagram.layout();
	view.custom = false;
	view.drag = None;
	write_layout(&mut app.ui, view);
	fit(app, id, true);
}

// --- Pointer and key handlers (wired directly, they carry coordinates) ---

fn canvas_down(app: &mut Tern, id: u64, x: f32, y: f32, card: Option<NodeId>) {
	let Some(sqlite) = app.stage.registered_mut::<SqliteView>(id) else {
		return;
	};
	let view = &mut sqlite.diagram;
	let Some(local) = canvas_local(&app.ui, view.canvas, x, y) else {
		return;
	};
	view.flight = None;
	// Use the card the document hit, so overlap obeys paint order.
	let index = card.and_then(|card| view.cards.iter().position(|&node| node == card));
	let (kind, table_x, table_y) = match index {
		Some(index) => {
			let (tx, ty) = view.positions[index];
			(DragKind::Table(index), tx, ty)
		},
		None => (DragKind::Pan, 0.0, 0.0),
	};
	view.drag = Some(Drag {
		kind,
		start_x: local.x,
		start_y: local.y,
		origin: view.camera.origin,
		zoom: view.camera.zoom,
		table_x,
		table_y,
		moved: false,
	});
}

fn canvas_move(app: &mut Tern, id: u64, x: f32, y: f32) {
	let Some(sqlite) = app.stage.registered_mut::<SqliteView>(id) else {
		return;
	};
	let view = &mut sqlite.diagram;
	let Some(drag) = view.drag else {
		return;
	};
	let Some(local) = canvas_local(&app.ui, view.canvas, x, y) else {
		return;
	};

	let dx = local.x - drag.start_x;
	let dy = local.y - drag.start_y;
	if !drag.moved && dx.abs() + dy.abs() < DRAG_THRESHOLD {
		return;
	}
	view.drag = Some(Drag { moved: true, ..drag });

	match drag.kind {
		DragKind::Pan => {
			// The page follows the pointer: the origin moves opposite the
			// view-space delta, scaled by the zoom at the drag's start.
			view.camera.origin = drag.origin - DVec2::new(f64::from(dx), f64::from(dy)) / drag.zoom;
			apply_camera(&mut app.ui, view);
		},
		DragKind::Table(index) => {
			let nx = drag.table_x + dx / drag.zoom as f32;
			let ny = drag.table_y + dy / drag.zoom as f32;
			view.positions[index] = (nx, ny);
			view.custom = true;
			place_card(&mut app.ui, view.cards[index], (nx, ny));
			if let Some(diagram) = &view.diagram {
				for &edge in &view.card_links[index] {
					app.ui.set_attr(
						view.edge_paths[edge],
						"d",
						link_path(&diagram.links[edge], &view.positions),
					);
				}
			}
		},
	}
}

fn place_card(ui: &mut Document, card: NodeId, (x, y): (f32, f32)) {
	ui.style(card)
		.set(Property::Transform, Transform::translate(Length::Px(x), Length::Px(y)));
}

fn write_layout(ui: &mut Document, view: &DiagramView) {
	for (&card, &position) in view.cards.iter().zip(&view.positions) {
		place_card(ui, card, position);
	}
	let Some(diagram) = &view.diagram else {
		return;
	};
	for (&path, link) in view.edge_paths.iter().zip(&diagram.links) {
		ui.set_attr(path, "d", link_path(link, &view.positions));
	}
}

fn canvas_up(app: &mut Tern, id: u64) {
	let Some(sqlite) = app.stage.registered_mut::<SqliteView>(id) else {
		return;
	};
	let view = &mut sqlite.diagram;
	let Some(drag) = view.drag.take() else { return };

	// A press on a table that never became a drag opens the table.
	if let DragKind::Table(index) = drag.kind
		&& !drag.moved
		&& let Some(diagram) = &view.diagram
	{
		let table = diagram.tables[index].id.clone();
		super::open_diagram_table(app, id, &table);
	}
}

fn canvas_cancel(app: &mut Tern, id: u64) {
	let Some(sqlite) = app.stage.registered_mut::<SqliteView>(id) else {
		return;
	};
	sqlite.diagram.drag = None;
}

/// Two-finger scroll pans; Cmd/Ctrl + wheel zooms about the pointer — the
/// disassembler graph's wheel grammar. Direct: no glide.
fn canvas_wheel(
	app: &mut Tern,
	id: u64,
	x: f32,
	y: f32,
	delta: Vec2,
	precise: bool,
	mods: Modifiers,
) {
	let Some(sqlite) = app.stage.registered::<SqliteView>(id) else {
		return;
	};
	let canvas = sqlite.diagram.canvas;
	let Some(local) = canvas_local(&app.ui, canvas, x, y) else {
		return;
	};
	let at = DVec2::new(f64::from(local.x), f64::from(local.y));

	let Some(sqlite) = app.stage.registered_mut::<SqliteView>(id) else {
		return;
	};
	let view = &mut sqlite.diagram;
	view.flight = None;
	if mods.primary || mods.secondary {
		let speed = if precise {
			WHEEL_ZOOM_PRECISE
		} else {
			WHEEL_ZOOM_NOTCH
		};
		let factor = (-f64::from(delta.y) * speed).exp();
		let new_zoom = (view.camera.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
		view.camera = view.camera.zoomed_about(at, new_zoom);
	} else {
		let (mut dx, mut dy) = (f64::from(delta.x), f64::from(delta.y));
		if mods.shift && dx == 0.0 {
			(dx, dy) = (dy, 0.0);
		}
		view.camera.origin += DVec2::new(dx, dy) / view.camera.zoom.max(MIN_ZOOM);
	}
	apply_camera(&mut app.ui, view);
}

fn zoom_at_pointer(app: &mut Tern, id: u64, x: f32, y: f32, factor: f64) {
	if !factor.is_finite() || factor <= 0.0 {
		return;
	}
	let Some(sqlite) = app.stage.registered::<SqliteView>(id) else {
		return;
	};
	let canvas = sqlite.diagram.canvas;
	let Some(local) = canvas_local(&app.ui, canvas, x, y) else {
		return;
	};
	let at = DVec2::new(f64::from(local.x), f64::from(local.y));
	let Some(sqlite) = app.stage.registered_mut::<SqliteView>(id) else {
		return;
	};
	let view = &mut sqlite.diagram;
	view.flight = None;
	let new_zoom = (view.camera.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
	if (new_zoom - view.camera.zoom).abs() < f64::EPSILON {
		return;
	}
	view.camera = view.camera.zoomed_about(at, new_zoom);
	apply_camera(&mut app.ui, view);
}

fn canvas_key(app: &mut Tern, id: u64, key: DiagramKey) {
	match key {
		DiagramKey::ZoomIn => zoom_step(app, id, 1.25, false),
		DiagramKey::ZoomOut => zoom_step(app, id, 0.8, false),
		DiagramKey::Fit => fit(app, id, true),
		DiagramKey::PanLeft => pan_by(app, id, PAN_STEP, 0.0),
		DiagramKey::PanRight => pan_by(app, id, -PAN_STEP, 0.0),
		DiagramKey::PanUp => pan_by(app, id, 0.0, PAN_STEP),
		DiagramKey::PanDown => pan_by(app, id, 0.0, -PAN_STEP),
	}
}

/// Pans the camera by (`dx`, `dy`) viewport px.
fn pan_by(app: &mut Tern, id: u64, dx: f64, dy: f64) {
	let Some(sqlite) = app.stage.registered_mut::<SqliteView>(id) else {
		return;
	};
	let view = &mut sqlite.diagram;
	let mut target = view.camera;
	target.origin -= DVec2::new(dx, dy) / target.zoom;
	move_camera(&mut app.ui, view, target, false);
}

/// Reveals the focused header within the camera's clipped viewport.
fn reveal_focused(app: &mut Tern, id: u64, header: NodeId) {
	let Some(sqlite) = app.stage.registered::<SqliteView>(id) else {
		return;
	};
	let canvas = sqlite.diagram.canvas;
	if app.ui.focused() != Some(header) || canvas == NodeId::default() {
		return;
	}
	let viewport = app.ui.rect(canvas).raw();
	let bounds = app.ui.rect(header).raw();
	if viewport.is_empty() || bounds.is_empty() {
		return;
	}
	let zoom = app.ui.zoom_of(canvas);
	let offset = |start: f32, extent: f32, available: f32| {
		let padding = 16.0_f32.min(available / 8.0);
		let max_start = (available - padding - extent).max(padding);
		f64::from(zoom.local(start.clamp(padding, max_start) - start))
	};
	let shift = DVec2::new(
		offset(bounds.x - viewport.x, bounds.w, viewport.w),
		offset(bounds.y - viewport.y, bounds.h, viewport.h),
	);
	let Some(sqlite) = app.stage.registered_mut::<SqliteView>(id) else {
		return;
	};
	let view = &mut sqlite.diagram;
	let mut target = view.camera;
	target.origin -= shift / target.zoom;
	move_camera(&mut app.ui, view, target, false);
}
