# 09 – UI workspace in the editor

## Goal

UI documents from plan 08 are built in the editor: a node tree, an inspector, a canvas
that shows the real runtime result at a chosen resolution, and sample values to preview
bindings. No RON by hand.

## Scope

- Workspace "UI" with five panels: Nodes, Canvas, Inspector, Styles, Preview Values.
- Creating, renaming, deleting `.ui.ron` documents through the asset browser.
- Canvas: select, move anchored nodes, resize fixed-size nodes, resolution presets.
- Undo/redo per document.

Not in scope: free-form absolute drawing like a design tool, animation timelines,
multi-select editing, visual binding graphs, editing while the game runs inside the
canvas (hot reload into the running game, plan 01, covers that).

## Current state

- The editor shows maps through the runtime (`preview.rs`) and single assets on a stage
  for the Collider/LOD/Animation workspaces (`Editor::staging()`).
- The editor's own UI is egui (`bevy_egui` 0.43). `mge_editor` builds Bevy with default
  features, so `bevy_ui` is available in the editor process.
- Thumbnails already render cameras into images and show them in egui
  (`crates/mge_editor/src/thumbnails.rs`) – that is the pattern for the canvas.

## Decisions

1. **The canvas is the runtime.** The editor enables `mge_runtime`'s `ui` feature and
   shows the document with the same spawn code, rendered by a dedicated camera into an
   image that egui displays. No second renderer that could differ from the game.
2. **Editing is tree + inspector first.** The canvas offers direct manipulation only
   where flexbox allows an unambiguous result (anchor offset, pixel sizes). Everything
   else is set in the inspector. This keeps the editor small and predictable.
3. **Sample values are stored in the document** (`UiDef::preview`) so a preview looks the
   same for everyone; the export strips them.
4. The editor's canvas uses a **separate `UiValues` instance**: the runtime's binding
   systems read values through a component on the interface root when present
   (`UiValuesOverride(UiValues)`), else the resource. (Add that to plan 08's binding
   code in step 1 of this plan.)

## Data format additions (`mge_format::ui`)

```rust
pub struct UiDef { .., pub preview: UiPreviewDef }

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UiPreviewDef {
    /// Sample values by name. Lists: `List` of `Struct`s with an "id" entry.
    pub values: BTreeMap<String, PropertyValue>,
}

impl UiDef {
    /// Every value name the document reads, with what it is used as.
    pub fn bindings(&self) -> Vec<UiBinding>;   // { name, usage: Text | Flag | Number | List { fields: Vec<String> } }
    pub fn next_id(&self) -> u32;
    pub fn children(&self, parent: Option<u32>) -> impl Iterator<Item = &UiNodeDef>;
    /// Moves a node (and its subtree) under `parent` before sibling index `at`.
    pub fn reparent(&mut self, id: u32, parent: Option<u32>, at: usize) -> bool;  // false if it would create a cycle
    pub fn remove(&mut self, id: u32) -> Vec<UiNodeDef>;   // node and descendants
    pub fn duplicate(&mut self, id: u32) -> Option<u32>;
}
```

Adding `preview` to `UiDef` happens before any binary of this kind matters; if plan 08
has shipped exports, bump as conventions §3 says.

## Editor plumbing (conventions §5.6–5.9)

- `UI_EXTENSION = ".ui.ron"`, `is_ui`, `AssetKinds::interfaces`.
- `UiDoc` (copy of `ClipDoc` with `def: UiDef`), `Project::interface(path)`,
  `Project::add_interface(name)` (writes a document with one root `Panel` named "root",
  width/height `Percent(100)`), list entry in `world.documents`.
- `browse::Kind::Interface`, icon `theme::icon::LAYOUT`, "New Interface" in
  `create_items`, double click opens the workspace.
- Save unit, undo dispatch for `Workspace::Ui`.
- Export: clear `preview` in the snapshot copy before writing.
- Editor state: `pub ui_edit: UiEdit { doc: Option<String>, node: Option<u32>,
  style: Option<String>, resolution: UVec2, zoom: Zoom /* Fit | Percent(f32) */,
  show_bounds: bool, expanded: HashSet<u32> }`.

## Workspace layout

`Workspace::Ui`, label "UI", key "ui"; `staging()` true.

```
+------------+--------------------------------+--------------+
| Nodes      | Canvas                         | Inspector    |
| (tree)     |                                |              |
+------------+                                |              |
| Styles |   |                                |              |
| Preview    |                                |              |
+------------+--------------------------------+--------------+
    20 %                  55 %                      25 %
```

Tabs: `UiNodes`, `UiCanvas`, `UiInspector`, `UiStyles`, `UiPreview` (Styles and Preview
share one tab group). Toolbar (the `match` in `toolbar()`): document name, resolution
combo (1920×1080, 1280×720, 2560×1440, 3440×1440, 1080×1920, "window"), zoom
`theme::segmented` Fit / 100 %, `theme::icon_toggle` "show bounds", and
`theme::icon_toggle` "interact" (off = clicks select nodes, on = clicks go to the
interface so hover/pressed looks can be tried).

### Nodes panel (`ui/ui_nodes.rs`)

- Built with the helpers of `ui/tree.rs` like the hierarchy (`ui/hierarchy.rs` is the
  template: rows, search, expand state, drag payload, rename).
- Row: widget icon, name (falls back to the widget kind when empty), weak suffix for the
  main binding (`{gold}` / `if shop_open` / `× generators`).
  Icons: Panel `SQUARE`, Text `TEXT_T`, Image `IMAGE`, Button `CURSOR_CLICK`, Bar
  `BATTERY_MEDIUM`, List `LIST`, Slider `SLIDERS_HORIZONTAL`, Toggle `TOGGLE_LEFT`,
  Instance `LINK`, Slot `PUZZLE_PIECE` (add missing constants to `theme::icon`).
- Header: search field + `icon_button` plus opening a menu with the widget kinds.
  New nodes become the last child of the selected node (or a sibling after it when the
  selected node can not have children: Text, Image, Bar, Slider, Toggle, Slot, Instance).
- Drag and drop reorders and reparents (`UiDef::reparent`); a drop indicator line shows
  the target position; dropping into a `List` that already has a child is refused with
  the status "a list repeats exactly one child".
- Context menu: Rename (F2), Duplicate (Ctrl+D), Delete (Delete), Wrap in Panel,
  Copy / Paste (Ctrl+C / Ctrl+V; editor-internal clipboard `Vec<UiNodeDef>`, ids are
  remapped on paste like `Editor::paste` does for entities).
- `theme::WARN` dot on rows that `UiDef::problems()` names; hover shows the problem.

### Inspector panel (`ui/ui_inspector.rs`)

Sections with `theme::section`, rows with the inspector helpers (`grid`, `row`, `drag`,
`vec2`, `color`, `pick`, `choice`). Clone–edit–compare on the selected `UiNodeDef`, then
`doc.checkpoint(true)`, write back, `doc.touch()`.

1. **Node**: name; widget kind (`choice`; changing it keeps layout and look).
2. **Widget** (depends on kind):
   - Text: multi-line `text_field`; below it a weak line listing unknown placeholders.
   - Image: `pick` (images), tint, keep aspect.
   - Button: action (text field with a dropdown of action names used anywhere in the
     project's interfaces), argument, repeat.
   - Bar: value name (dropdown of known names), fill (colour or image), direction.
   - List: items name. Slider: value, min, max, step, action. Toggle: value, action.
   - Instance: `pick` (interfaces).
3. **Layout**: direction (`segmented` with icons row/column), wrap, gap, align and
   justify as two rows of `segmented` icon buttons, padding and margin as four `drag`s in
   one row each (L R T B) with a link toggle "all sides", width and height as a mode
   `choice` (Auto / Px / Percent / Fill) + `drag`, min, max, scroll (`segmented`), clip.
   "pin to" 3×3 grid of small toggle buttons for `anchor` (click the active one again to
   clear) + offset `vec2`.
4. **Look**: style (`choice` of style names + "none"); each overridable field with a
   leading checkbox-like `theme::switch` meaning "override the style" (off = `None`,
   the row shows the inherited value greyed out): background (mode colour/image, colour,
   image `pick`, slice), border (width, colour), radius, opacity, text (size, colour,
   font `pick`, bold, align). Subsections `theme::fold` "hovered", "pressed", "disabled"
   for interactive widgets.
5. **Behaviour**: visible if, enabled if (dropdowns of known flag names, free text
   allowed), tooltip.

No node selected: document settings – reference size (`vec2` + preset combo), scale
mode, theme (`pick` of interfaces).

### Styles panel (`ui/ui_styles.rs`)

List of styles (`theme::list_row`: a small swatch showing background and text colour,
name, weak "based on x"). Plus button, rename inline, delete (nodes using it fall back
to no style; show the count in the confirm text). Selecting a style shows its `UiLookDef`
in the Inspector panel instead of a node (same Look section, plus "based on" combo).

### Preview Values panel (`ui/ui_preview.rs`)

One row per `UiDef::bindings()` entry, grouped by usage:

- Flag → `theme::switch`. Number → `drag`. Text → `text_field`.
  Big → text field parsed as `Big`.
- List → `theme::fold` "generators (3)" with a count `drag` (0–200) that adds/removes
  sample items (ids `item_0`…), and per item the fields the template reads.
- Value kind is taken from the stored sample (default: Text for `{x}`, Number for
  `{x:0.1}`/`percent`/`int`/bars, Big for `short`/`sci`), changeable with a small kind
  `choice`.
- Names in `preview.values` that nothing reads any more are listed weak with a trash
  button.

Edits go through the doc's undo stack like everything else.

### Canvas panel (`ui/ui_canvas.rs` + `crates/mge_editor/src/ui_stage.rs`)

Rendering (`ui_stage.rs`, a Bevy plugin function):

- A camera `UiStageCamera` (`Camera2d`, `order` below the viewport camera, own
  `RenderLayers`, clear colour `theme::BG`) rendering to an `Image` of the chosen
  resolution (recreate the image when the resolution changes; register it with
  `EguiUserTextures` as `thumbnails.rs` does). Active only while `workspace == Ui`.
- The interface root is spawned through the runtime's spawn code with
  `UiTargetCamera(stage_camera)` and `UiValuesOverride` built from `preview.values`.
  It is respawned when `doc.revision` changes (debounce: at most once per frame).
  The document is fed as an asset added by hand (`Assets<MgeUi>::add`), the way the
  preview feeds unsaved maps (see how `preview.rs` builds `MgeMap` from the edited def).
- `UiScale` is global in Bevy; the stage must not change the editor. Scaling for the
  stage is done by rendering at the real target resolution and letting the runtime
  compute its scale from the stage image size – implement the runtime's scale as a
  per-root value passed into `node_of` (multiply reference pixels) instead of the global
  `UiScale` **if** `UiScale` turns out to affect bevy_egui or the editor window; check
  first, keep `UiScale` if it does not.

Panel:

- Shows the image letterboxed in the panel rect (Fit) or at 100 % inside a scroll area;
  checker or `theme::SURFACE` backdrop around it.
- Node rects: read `ComputedNode` (size) and `UiGlobalTransform` (centre) of the spawned
  entities (`UiNode { id }` → entity map kept by `ui_stage.rs`) into
  `Vec<(u32, Rect)>` in image pixels each frame; the panel maps them to screen.
- Overlays drawn with `ui.painter()`: selected node outline `theme::ACCENT` 2 px,
  its parent 1 px `theme::ACCENT_SOFT`, hovered node 1 px `theme::TEXT_WEAK`; with
  "show bounds" every node 1 px `theme::BORDER`; padding of the selected node as a
  translucent inner band.
- Click (interact off): select the deepest node under the cursor (smallest rect
  containing the point, ties → later in tree order); click again cycles to its parent.
  Double click on a Text node focuses its text field in the inspector.
- Drag on the selected node when it has an `anchor`: changes `anchor.offset` in
  reference pixels (divide screen delta by the display scale and the ui scale).
  Shift constrains to one axis; the snapping setting of the editor rounds to whole px.
- Eight resize handles (6×6 px squares, `theme::ACCENT`) when width/height are `Px`:
  dragging changes those sizes; `Auto`/`Percent`/`Fill` axes show no handle on that axis.
- Interact on: forward pointer position/presses to Bevy picking for the stage camera's
  target. **This is the hardest part**: Bevy's pointer lives on the window. Implement by
  writing `PointerInput` messages for a custom `PointerId::Custom(..)` located on the
  image target (see `bevy_picking-0.20.1/src/pointer.rs`, `Location { target, position }`
  with `NormalizedRenderTarget::Image`). If that proves unreliable, ship without
  "interact" and instead add three buttons to the toolbar that force the selected
  node's state for preview: normal / hovered / pressed / disabled (the stage inserts
  `Hovered(true)`, `Pressed`, `InteractionDisabled` on that entity). Implement the
  forced-state buttons first; they are needed anyway.
- Empty document state: centred weak text "add a node to start".

## Steps

1. Format additions + `UiValuesOverride` in the runtime + tests.
2. Project plumbing, asset browser, workspace with empty panels.
3. Stage camera + image + canvas display (no interaction).
4. Nodes panel (tree, add, delete, rename, drag and drop, copy/paste).
5. Inspector: Node, Widget, Layout sections. 6. Look section, Styles panel.
7. Preview Values panel. 8. Canvas overlays + click selection.
9. Canvas move/resize. 10. Forced states; then optional "interact".
11. Problems display. 12. Build the game's HUD and shop with it; fix what is awkward.

## Tests

- format: `reparenting_under_a_descendant_is_refused`, `removing_a_node_takes_its_subtree`,
  `duplicating_gives_new_ids`, `bindings_list_every_placeholder`,
  `list_bindings_know_their_fields`.
- editor: `a_new_interface_is_listed_in_the_world`, `editing_a_node_can_be_undone`,
  `pasted_nodes_get_new_ids`, `the_deepest_node_under_the_cursor_is_picked` (pure
  function over `Vec<(u32, Rect)>` + tree order), `dragging_changes_the_anchor_offset`
  (pure function), `the_export_drops_preview_values`; id tests with the five panels
  (one with a node selected, one with a style selected).

## Done when

- A HUD with currency text, a scrolling generator list (sample items) and a button with
  hover/pressed looks is built entirely in the editor and shows identically in the game.
- Changing the resolution preset shows the layout at that size.
- Undo/redo restores every edit, including drag and drop in the tree.

## Pitfalls

- The stage shows runtime entities; never read layout from the definition for overlays,
  always from `ComputedNode` (one frame late after a respawn – keep the last rects until
  new ones exist to avoid flicker).
- Respawning on every keystroke resets scroll positions in the preview; acceptable, but
  debounce to once per frame.
- egui ids: tree rows by node id, inspector rows by field path; run the id tests.
- The stage camera must not render the map and the viewport camera must not render the
  interface: use `UiTargetCamera` and render layers, and deactivate the viewport camera's
  UI by never spawning interface roots without a target.
