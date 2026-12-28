//! The Schema Diagram area: a full-panel graph of the database's tables and
//! their foreign-key links.
//!
//! Every table is a card listing its columns with their types and PK/FK
//! marks; edges run from a foreign-key column row to the referenced
//! primary-key row. The canvas pans by scrolling or dragging the background,
//! zooms with a pinch, ⌘/Ctrl and the wheel, or the toolbar buttons, and fits
//! the whole graph with one action. Table cards drag to reposition; a click
//! on a card opens its data. Arrange returns every table to the grid.
//! Keyboard focus on a card out of sight brings it into view.
//!
//! ```text
//! .sq-area.sq-diagram
//!   .sq-dg-bar     [fit] [−] [+] │ [arrange]
//!   .sq-dg-canvas  the pan/zoom viewport (tabindex; keys: + − 0, arrows pan)
//!     .sq-dg-world from the canvas's center: translate(pan) scale(zoom)
//!       <svg class="sq-dg-edges">  one <path> per foreign key
//!       .sq-dg-table  absolutely positioned cards
//!         .sq-dg-t-head   table name
//!         .sq-dg-t-row    column name · type · PK/FK marks
//!   .sq-dg-empty   calm empty state when the schema has no tables
//! ```
//!
//! The model ([`model`]) extracts tables, columns and links from the
//! schema and provides the initial table layout. The camera is a
//! [`plane::Cam`]; the view writes it, the cards' positions and the edges
//! straight to their nodes, so a drag never renders the pane.

mod model;

use stencil_db::sqlite::{ObjectId, schema::Schema};
use stencil_hash::HashMap;
use stencil_i18n::tr;
use stencil_kit::motion::plane::{self, Cam, Flight, Plan, Viewport, WorldBox};
use stencil_math::Vec2;
use stencil_ui::{
	Document, EventKind, Key, Modifiers, NodeId, PointerButton, RetainedComponent, Tag,
	css::{Property, Transform},
	ui,
};
use tern_icons::Icon;

use self::model::{Diagram, HEADER_HEIGHT, ROW_HEIGHT, TABLE_WIDTH};
use super::SqliteView;
use crate::view::Tern;

/// The smallest zoom (5%, for large schemas).
const MIN_ZOOM: f32 = 0.05;
/// The largest zoom (250%).
const MAX_ZOOM: f32 = 2.5;
/// The largest zoom fitting picks, so a few tables don't fill the view.
const FIT_ZOOM: f32 = 1.25;
/// One step of the zoom buttons and keys.
const ZOOM_STEP: f32 = 1.25;
/// The camera's flight to a fit, a zoom step or a focused card, ms.
const FLY_MS: f64 = 260.0;
/// Pointer travel (px) before a press becomes a drag.
const DRAG_THRESHOLD: f32 = 4.0;
/// Padding around the content when fitting, in viewport px.
const FIT_MARGIN: f32 = 48.0;
/// Room kept around a card brought into view, in viewport px.
const REVEAL_MARGIN: f32 = 24.0;
/// One arrow-key pan step, in viewport px.
const PAN_STEP: f32 = 60.0;

/// An action from the toolbar buttons and the canvas's keys.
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
	/// Move the camera by this many viewport px.
	Pan(Vec2),
	/// Show a table's data.
	Open(ObjectId),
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
	kind:  DragKind,
	/// Where the pointer went down, canvas-local.
	start: Vec2,
	/// The camera when the drag started.
	cam:   Cam,
	/// The table's position when the drag started.
	table: (f32, f32),
	/// Whether the pointer has moved past the threshold.
	moved: bool,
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
	empty:  bool,
}

/// The retained diagram pane.
struct DiagramPane;

/// The pane's mutable state.
struct DiagramPaneState {
	props:  DiagramProps,
	canvas: NodeId,
	world:  NodeId,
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
		(root, DiagramPaneState { props, canvas: NodeId::default(), world: NodeId::default() })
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
							<path class="sq-dg-edge"/>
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
	/// The world node, which carries the camera's transform.
	world:           NodeId,
	/// The table cards, in [`Diagram::tables`] order.
	cards:           Vec<NodeId>,
	/// The camera.
	cam:             Cam,
	/// The camera's flight under way.
	flight:          Option<Flight>,
	/// The table positions in world coordinates.
	positions:       Vec<(f32, f32)>,
	/// Whether the positions came from the user dragging (vs the grid).
	custom:          bool,
	/// The drag in progress.
	drag:            Option<Drag>,
	/// The schema sequence this view was last synced with.
	schema_seq:      Option<u64>,
	/// The graph built from that schema.
	diagram:         Diagram,
	/// Whether the camera has been fitted at least once.
	fitted:          bool,
}

/// Mounts block `id`'s diagram into `parent`.
pub(super) fn mount(ui: &mut Document, parent: NodeId, id: u64) -> DiagramView {
	let root = ui.mount_component::<DiagramPane>(parent, DiagramProps::default());
	let state = ui.component_state::<DiagramPane>(root);
	let (canvas, world) = state.map_or_else(Default::default, |s| (s.canvas, s.world));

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
		cards: Vec::new(),
		cam: Cam { x: 0.0, y: 0.0, k: 1.0 },
		flight: None,
		positions: Vec::new(),
		custom: false,
		drag: None,
		schema_seq: None,
		diagram: Diagram::default(),
		fitted: false,
	}
}

/// Wires the canvas pointer, wheel, key and focus events.
fn wire_canvas(ui: &mut Document, canvas: NodeId, id: u64) {
	ui.on(canvas, EventKind::PointerDown, move |doc, ev| {
		if ev.button != PointerButton::Primary || !ev.pointer.primary {
			return;
		}
		let (at, card) = (Vec2::new(ev.x, ev.y), card_of(doc, ev.target));
		doc.focus(canvas);
		doc.set_pointer_capture(canvas);
		ev.prevent();
		on_view(doc, id, move |view, ui| view.press(ui, at, card));
	});
	ui.on(canvas, EventKind::PointerMove, move |doc, ev| {
		if ev.pointer.primary {
			let at = Vec2::new(ev.x, ev.y);
			on_view(doc, id, move |view, ui| view.drag_to(ui, at));
		}
	});
	ui.on(canvas, EventKind::PointerUp, move |doc, ev| {
		if ev.pointer.primary {
			crate::view::defer(doc, move |app| release(app, id));
		}
	});
	ui.on(canvas, EventKind::PointerCancel, move |doc, _| {
		on_view(doc, id, |view, _| view.drag = None);
	});
	ui.on(canvas, EventKind::Wheel, move |doc, ev| {
		let (at, delta, precise, mods) = (Vec2::new(ev.x, ev.y), ev.delta, ev.precise, ev.mods);
		ev.prevent();
		on_view(doc, id, move |view, ui| view.wheel(ui, at, delta, precise, mods));
	});
	ui.on(canvas, EventKind::Magnify, move |doc, ev| {
		let (at, scale) = (Vec2::new(ev.x, ev.y), ev.scale);
		ev.prevent();
		on_view(doc, id, move |view, ui| {
			view.drag = None;
			view.zoom_at(ui, at, scale);
		});
	});
	ui.on(canvas, EventKind::KeyDown, move |doc, ev| {
		if ev.mods.primary || ev.mods.secondary || ev.mods.alt {
			return;
		}
		let act = match ev.key {
			Some(Key::Char('+' | '=')) => DiagramAct::ZoomIn,
			Some(Key::Char('-')) => DiagramAct::ZoomOut,
			Some(Key::Char('0')) => DiagramAct::Fit,
			Some(Key::Left) => DiagramAct::Pan(Vec2::new(-PAN_STEP, 0.0)),
			Some(Key::Right) => DiagramAct::Pan(Vec2::new(PAN_STEP, 0.0)),
			Some(Key::Up) => DiagramAct::Pan(Vec2::new(0.0, -PAN_STEP)),
			Some(Key::Down) => DiagramAct::Pan(Vec2::new(0.0, PAN_STEP)),
			_ => return,
		};
		ev.prevent();
		doc.emit(canvas, act);
	});
	ui.on(canvas, EventKind::FocusIn, move |doc, ev| {
		if let Some(card) = card_of(doc, ev.target) {
			on_view(doc, id, move |view, ui| view.reveal(ui, card));
		}
	});
}

/// The table card `node` is in, if any.
fn card_of(doc: &Document, node: NodeId) -> Option<NodeId> {
	doc.closest(node, ".sq-dg-table")
}

/// Runs `f` on block `id`'s diagram once the event is handled.
fn on_view(doc: &mut Document, id: u64, f: impl FnOnce(&mut DiagramView, &mut Document) + 'static) {
	crate::view::defer(doc, move |app| {
		if let Some(sqlite) = app.stage.registered_mut::<SqliteView>(id) {
			f(&mut sqlite.diagram, &mut app.ui);
		}
	});
}

/// Brings the diagram up to date with the view's schema. Tables the user
/// placed stay where they are.
pub(super) fn sync(ui: &mut Document, view: &mut DiagramView, schema: &Schema, schema_seq: u64) {
	if view.schema_seq == Some(schema_seq) {
		return;
	}
	view.schema_seq = Some(schema_seq);

	let diagram = Diagram::from_schema(schema);
	view.positions = if view.custom {
		let placed: HashMap<&ObjectId, (f32, f32)> = view
			.diagram
			.tables
			.iter()
			.map(|t| &t.id)
			.zip(view.positions.iter().copied())
			.collect();
		diagram.layout_around(&placed)
	} else {
		diagram.layout()
	};
	// A drag holds its table by index, which the new schema may move.
	view.drag = None;

	let tables: Vec<TableProps> = diagram
		.tables
		.iter()
		.map(|table| TableProps {
			id:      table.id.clone(),
			name:    if table.id.schema == "main" {
				table.id.name.clone()
			} else {
				table.id.to_string()
			},
			height:  table.height(),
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
	view.diagram = diagram;

	let empty = tables.is_empty();
	ui.patch_component::<DiagramPane>(view.root, DiagramProps { tables, empty });
	if let Some(state) = ui.component_state::<DiagramPane>(view.root) {
		view.canvas = state.canvas;
		view.world = state.world;
	}
	view.cards = ui
		.query_all_in(view.world, ".sq-dg-table")
		.unwrap_or_default();
	view.write_tables(ui);
	view.write_camera(ui);

	if !view.fitted && !empty && view.canvas != NodeId::default() {
		view.fitted = true;
		let id = view.id;
		ui.after_layout(view.canvas, move |doc| {
			on_view(doc, id, |view, ui| {
				if let Some(to) = view.framing(ui) {
					view.steer(ui, to);
				}
			});
		});
	}
}

/// Builds the SVG path for every foreign-key link.
fn build_edges(diagram: &Diagram, positions: &[(f32, f32)]) -> String {
	use std::fmt::Write as _;

	let mut edges = String::new();
	for link in &diagram.links {
		let Some(&(fx, fy)) = positions.get(link.from) else {
			continue;
		};
		let Some(&(tx, ty)) = positions.get(link.to) else {
			continue;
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
		let _ = write!(
			edges,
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
	}
	edges
}

impl DiagramView {
	/// The canvas's size in its own px, once it is laid out.
	fn viewport(&self, ui: &mut Document) -> Option<Viewport> {
		if self.canvas == NodeId::default() {
			return None;
		}
		let rect = ui.rect(self.canvas).raw();
		let zoom = ui.zoom_of(self.canvas);
		let v = Viewport { ox: 0.0, oy: 0.0, w: zoom.local(rect.w), h: zoom.local(rect.h) };
		(v.w > 0.0 && v.h > 0.0).then_some(v)
	}

	/// The canvas-local point under viewport point `at`.
	fn local(&self, ui: &mut Document, at: Vec2) -> Vec2 {
		let rect = ui.rect(self.canvas).raw();
		let zoom = ui.zoom_of(self.canvas);
		(at - rect.origin()).map(|v| zoom.local(v))
	}

	/// Table `index`'s box in the world.
	fn table_box(&self, index: usize) -> Option<WorldBox> {
		let (&(x, y), table) = self
			.positions
			.get(index)
			.zip(self.diagram.tables.get(index))?;
		Some(WorldBox { x, y, w: TABLE_WIDTH, h: table.height() })
	}

	/// The camera showing every table. [`plane::fit_box`] stops at a zoom
	/// too close for a large schema.
	fn framing(&self, ui: &mut Document) -> Option<Cam> {
		let v = self.viewport(ui)?;
		let boxes: Vec<WorldBox> = (0..self.positions.len())
			.filter_map(|i| self.table_box(i))
			.collect();
		if boxes.is_empty() {
			return None;
		}
		let all = plane::union_box(&boxes);
		let pad = FIT_MARGIN.min(v.w.min(v.h) / 8.0) * 2.0;
		let k = ((v.w - pad) / all.w)
			.min((v.h - pad) / all.h)
			.clamp(MIN_ZOOM, FIT_ZOOM);
		Some(Cam { x: all.x + all.w / 2.0, y: all.y + all.h / 2.0, k })
	}

	/// Where the camera is heading: a flight's end, else where it is.
	fn heading(&self) -> Cam {
		self.flight.map_or(self.cam, |f| f.to)
	}

	/// Flies the camera to `to`; at once under reduced motion.
	fn fly(&mut self, ui: &mut Document, to: Cam) {
		let Some(v) = self.viewport(ui) else {
			return;
		};
		let ms = if ui.reduced_motion { 0.0 } else { FLY_MS };
		match plane::plan(&v, self.cam, to, ms, ui.now) {
			Plan::Jump => self.steer(ui, to),
			Plan::Fly(flight) => self.flight = Some(flight),
		}
	}

	/// Moves the camera at once, as the user's hand does; no flight goes on.
	fn steer(&mut self, ui: &mut Document, to: Cam) {
		self.flight = None;
		self.cam = to;
		self.write_camera(ui);
	}

	/// Steps the camera's flight to app time `now`; whether it still flies.
	fn step(&mut self, ui: &mut Document, now: f64) -> bool {
		let Some(flight) = self.flight else {
			return false;
		};
		let p = flight.progress(now);
		if p < 1.0 {
			self.cam = flight.at(p);
			self.write_camera(ui);
			return true;
		}
		self.steer(ui, flight.to);
		false
	}

	/// Zooms by `factor` about the view's center.
	fn zoom_step(&mut self, ui: &mut Document, factor: f32) {
		let from = self.heading();
		self.fly(ui, Cam { k: (from.k * factor).clamp(MIN_ZOOM, MAX_ZOOM), ..from });
	}

	/// Zooms by `factor` about viewport point `at`.
	fn zoom_at(&mut self, ui: &mut Document, at: Vec2, factor: f32) {
		let Some(v) = self.viewport(ui) else {
			return;
		};
		let local = self.local(ui, at);
		let k = (self.cam.k * factor).clamp(MIN_ZOOM, MAX_ZOOM);
		self.steer(ui, plane::zoom_to(&v, &self.cam, k, local.x, local.y));
	}

	/// Moves the camera by `delta` viewport px.
	fn pan(&mut self, ui: &mut Document, delta: Vec2) {
		let Cam { x, y, k } = self.cam;
		self.steer(ui, Cam { x: x + delta.x / k, y: y + delta.y / k, k });
	}

	/// A wheel or trackpad scroll pans, sideways with Shift; with ⌘ or Ctrl
	/// it zooms about the pointer.
	fn wheel(&mut self, ui: &mut Document, at: Vec2, delta: Vec2, precise: bool, mods: Modifiers) {
		if mods.primary || mods.secondary {
			let speed = if precise { 0.005 } else { 0.0025 };
			self.zoom_at(ui, at, (-delta.y * speed).exp());
		} else if mods.shift && delta.x == 0.0 {
			self.pan(ui, Vec2::new(delta.y, 0.0));
		} else {
			self.pan(ui, delta);
		}
	}

	/// Brings `card` into view, moving no more than it takes.
	fn reveal(&mut self, ui: &mut Document, card: NodeId) {
		let index = self.cards.iter().position(|&c| c == card);
		let Some((b, v)) = index.and_then(|i| self.table_box(i)).zip(self.viewport(ui)) else {
			return;
		};
		let Cam { x, y, k } = self.heading();
		let x = reveal_axis(x, (v.w / 2.0 - REVEAL_MARGIN) / k, b.x, b.x + b.w);
		let y = reveal_axis(y, (v.h / 2.0 - REVEAL_MARGIN) / k, b.y, b.y + b.h);
		self.fly(ui, Cam { x, y, k });
	}

	/// Starts a drag of `card`, or of the background.
	fn press(&mut self, ui: &mut Document, at: Vec2, card: Option<NodeId>) {
		let index = card.and_then(|card| self.cards.iter().position(|&c| c == card));
		self.flight = None;
		self.drag = Some(Drag {
			kind:  index.map_or(DragKind::Pan, DragKind::Table),
			start: self.local(ui, at),
			cam:   self.cam,
			table: index
				.and_then(|i| self.positions.get(i).copied())
				.unwrap_or_default(),
			moved: false,
		});
	}

	/// Follows the pointer to viewport point `at`.
	fn drag_to(&mut self, ui: &mut Document, at: Vec2) {
		let Some(mut drag) = self.drag else { return };
		let by = self.local(ui, at) - drag.start;
		if !drag.moved && by.x.abs() + by.y.abs() < DRAG_THRESHOLD {
			return;
		}
		drag.moved = true;
		self.drag = Some(drag);
		let (dx, dy) = (by.x / drag.cam.k, by.y / drag.cam.k);
		match drag.kind {
			DragKind::Pan => {
				self.steer(ui, Cam { x: drag.cam.x - dx, y: drag.cam.y - dy, k: drag.cam.k });
			},
			DragKind::Table(index) => {
				if let Some(position) = self.positions.get_mut(index) {
					*position = (drag.table.0 + dx, drag.table.1 + dy);
					self.custom = true;
					self.write_table(ui, index);
					self.write_edges(ui);
				}
			},
		}
	}

	/// Writes the camera to the world, which starts at the canvas's center:
	/// its size does not matter here, and the center holds as it resizes.
	fn write_camera(&self, ui: &mut Document) {
		if self.world == NodeId::default() {
			return;
		}
		let t = plane::translation(&Viewport { ox: 0.0, oy: 0.0, w: 0.0, h: 0.0 }, &self.cam);
		ui.style(self.world).set(Property::Transform, [
			Transform::translate(t.x as f32, t.y as f32),
			Transform::scale(self.cam.k),
		]);
	}

	/// Writes table `index`'s position to its card.
	fn write_table(&self, ui: &mut Document, index: usize) {
		if let Some((&card, &(x, y))) = self.cards.get(index).zip(self.positions.get(index)) {
			ui.style(card).var("--tx", x).var("--ty", y);
		}
	}

	/// Writes the links' path.
	fn write_edges(&self, ui: &mut Document) {
		let path = ui.query_all_in(self.world, ".sq-dg-edge");
		if let Some(&path) = path.unwrap_or_default().first() {
			ui.set_attr(path, "d", build_edges(&self.diagram, &self.positions));
		}
	}

	/// Writes every table's position and the links between them.
	fn write_tables(&self, ui: &mut Document) {
		for index in 0..self.cards.len() {
			self.write_table(ui, index);
		}
		self.write_edges(ui);
	}
}

/// The camera center on one axis nearest `center` whose view, `half` to each
/// side, shows `lo..=hi`; its start when it is larger than the view.
fn reveal_axis(center: f32, half: f32, lo: f32, hi: f32) -> f32 {
	center.max(hi - half).min(lo + half)
}

/// Steps every diagram's camera; whether one still flies.
pub(super) fn tick(app: &mut Tern) -> bool {
	let now = app.ui.now;
	let mut flying = false;
	for id in app.stage.registered_ids::<SqliteView>() {
		if let Some(sqlite) = app.stage.registered_mut::<SqliteView>(id) {
			flying |= sqlite.diagram.step(&mut app.ui, now);
		}
	}
	flying
}

/// Handles a toolbar button or key.
fn handle_action(app: &mut Tern, id: u64, act: &DiagramAct) {
	let Some(sqlite) = app.stage.registered_mut::<SqliteView>(id) else {
		return;
	};
	let (view, ui) = (&mut sqlite.diagram, &mut app.ui);
	match act {
		DiagramAct::Open(table) => super::open_diagram_table(app, id, table),
		DiagramAct::ZoomIn => view.zoom_step(ui, ZOOM_STEP),
		DiagramAct::ZoomOut => view.zoom_step(ui, 1.0 / ZOOM_STEP),
		DiagramAct::Pan(delta) => view.pan(ui, *delta),
		DiagramAct::Fit | DiagramAct::Arrange => {
			if matches!(act, DiagramAct::Arrange) {
				view.positions = view.diagram.layout();
				view.custom = false;
				view.write_tables(ui);
			}
			if let Some(to) = view.framing(ui) {
				view.fly(ui, to);
			}
		},
	}
}

/// Ends the drag; a press on a table that never became one opens the table.
fn release(app: &mut Tern, id: u64) {
	let Some(sqlite) = app.stage.registered_mut::<SqliteView>(id) else {
		return;
	};
	let view = &mut sqlite.diagram;
	if let Some(Drag { kind: DragKind::Table(index), moved: false, .. }) = view.drag.take()
		&& let Some(table) = view.diagram.tables.get(index)
	{
		let table = table.id.clone();
		super::open_diagram_table(app, id, &table);
	}
}

#[cfg(all(test, desktop))]
mod tests;
