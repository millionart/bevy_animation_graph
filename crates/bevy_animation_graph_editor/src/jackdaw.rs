use crate::{
    Cli, RenderLayers, UiCamera,
    ui::state_management::global::{
        active_fsm::{ActiveFsm, SetActiveFsm},
        active_graph::{ActiveGraph, SetActiveGraph},
        inspector_selection::{InspectorSelection, SetInspectorSelection},
    },
};
use bevy::{
    camera::Viewport,
    prelude::*,
    ui::{UiGlobalTransform, UiSystems},
    window::PrimaryWindow,
};
use bevy_animation_graph::core::{
    animation_graph::AnimationGraph, state_machine::high_level::StateMachine,
};
use bevy_egui::{EguiContextSettings, EguiGlobalSettings, EguiSchedule};
use jackdaw_editor_core::{inspector::file_card::SelectedFile, project::ProjectRoot};
use jackdaw_extension::prelude::*;

const PANEL: &str = "animation_graph.editor";

/// Opens an animation graph or state machine in the original editor inside Jackdaw.
#[derive(Default)]
pub struct AnimationGraphExtension;

impl JackdawExtension for AnimationGraphExtension {
    fn id(&self) -> String {
        PANEL.into()
    }
    fn label(&self) -> String {
        "Animation Graph Editor".into()
    }
    fn register(&self, ctx: &mut ExtensionRegistrar<'_>) {
        ctx.register_window(
            WindowDescriptor::new(PANEL)
                .with_name("Animation Graph Editor")
                .with_build(|panel| {
                    panel.spawn((
                        GraphPanel,
                        Node {
                            width: percent(100),
                            height: percent(100),
                            ..default()
                        },
                    ));
                }),
        )
        .register_operator::<OpenGraph>()
        .register_menu_entry::<OpenGraph>(TopLevelMenu::Tools);
    }
    fn app_plugin(&self) -> Option<Box<dyn Plugin>> {
        Some(Box::new(|app: &mut App| {
            crate::install_editor(app, false);
            app.insert_resource(Cli {
                asset_source: "assets".into(),
            })
            .add_systems(
                Startup,
                |mut commands: Commands, mut settings: ResMut<EguiGlobalSettings>| {
                    settings.auto_create_primary_context = false;
                    commands.spawn((
                        Camera2d,
                        UiCamera,
                        EguiSchedule::new(UiCamera),
                        RenderLayers::none(),
                        Camera {
                            order: 111,
                            is_active: false,
                            clear_color: ClearColorConfig::None,
                            ..default()
                        },
                    ));
                },
            )
            .add_systems(PostUpdate, fit_panel.after(UiSystems::Layout))
            .add_systems(Update, select_loaded);
        }))
    }
}

#[derive(Component)]
struct GraphPanel;

fn fit_panel(
    panels: Query<(&ComputedNode, &UiGlobalTransform, &InheritedVisibility), With<GraphPanel>>,
    window: Single<&Window, With<PrimaryWindow>>,
    mut camera: Single<(&mut Camera, &mut EguiContextSettings), With<UiCamera>>,
) {
    let bounds = panels.iter().find_map(|(node, transform, visible)| {
        if !visible.get() || node.size().min_element() < 1.0 {
            return None;
        }
        let half = node.size() * 0.5;
        let min = (transform.translation - half)
            .round()
            .as_uvec2()
            .min(window.physical_size());
        let max = (transform.translation + half)
            .round()
            .as_uvec2()
            .min(window.physical_size());
        let size = max.saturating_sub(min);
        (size.min_element() > 0).then_some(Viewport {
            physical_position: min,
            physical_size: size,
            ..default()
        })
    });
    camera.0.is_active = bounds.is_some();
    camera.1.capture_pointer_input = bounds.is_some();
    camera.0.viewport = bounds;
}

#[derive(Resource)]
enum Opening {
    Graph(Handle<AnimationGraph>),
    Fsm(Handle<StateMachine>),
}

fn select_loaded(pending: Option<Res<Opening>>, server: Res<AssetServer>, mut commands: Commands) {
    let Some(pending) = pending else { return };
    let (id, selection) = match &*pending {
        Opening::Graph(handle) => (handle.id().untyped(), InspectorSelection::ActiveGraph),
        Opening::Fsm(handle) => (handle.id().untyped(), InspectorSelection::ActiveFsm),
    };
    use bevy::asset::{LoadState, RecursiveDependencyLoadState};
    match (server.load_state(id), server.recursive_dependency_load_state(id)) {
        (LoadState::Failed(err), _) | (_, RecursiveDependencyLoadState::Failed(err)) => error!("Cannot open animation document: {err}"),
        (LoadState::Loaded, RecursiveDependencyLoadState::Loaded) => {
            match &*pending {
                Opening::Graph(handle) => commands.trigger(SetActiveGraph {
                    new: ActiveGraph {
                        handle: handle.clone(),
                    },
                }),
                Opening::Fsm(handle) => commands.trigger(SetActiveFsm {
                    new: ActiveFsm {
                        handle: handle.clone(),
                    },
                }),
            }
            commands.trigger(SetInspectorSelection { selection });
        }
        _ => return,
    }
    commands.remove_resource::<Opening>();
}

fn supported(path: &std::path::Path) -> bool {
    path.file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.ends_with(".animgraph.ron") || s.ends_with(".fsm.ron"))
}

#[operator(
    id = "animation_graph.open",
    label = "Open Animation Graph",
    name = "OpenGraph",
    allows_undo = false,
    params(path(String, default = "", doc = "Path relative to project assets."))
)]
fn open_graph(
    params: In<OperatorParameters>,
    project: Option<Res<ProjectRoot>>,
    selection: Query<&SelectedFile>,
    mut commands: Commands,
    server: Res<AssetServer>,
    mut files: ResMut<Cli>,
) -> OperatorResult {
    let Some(project) = project else {
        return OperatorResult::Cancelled;
    };
    let Ok(root) = project.assets_dir().canonicalize() else {
        return OperatorResult::Cancelled;
    };
    let path = params
        .as_str("path")
        .filter(|p| !p.is_empty())
        .map(|p| root.join(p))
        .or_else(|| {
            selection
                .iter()
                .map(|f| &f.path)
                .find(|p| supported(p))
                .cloned()
        })
        .or_else(|| {
            rfd::FileDialog::new()
                .set_directory(&root)
                .add_filter("Animation graph or state machine", &["ron"])
                .pick_file()
        });
    let Some(path) = path.and_then(|p| p.canonicalize().ok()) else {
        return OperatorResult::Cancelled;
    };
    let Ok(relative) = path.strip_prefix(&root) else {
        return OperatorResult::Cancelled;
    };
    if !supported(relative) {
        return OperatorResult::Cancelled;
    }
    let pending = if relative.to_string_lossy().ends_with(".fsm.ron") {
        Opening::Fsm(server.load(relative.to_owned()))
    } else {
        Opening::Graph(server.load(relative.to_owned()))
    };
    files.asset_source = root;
    commands.insert_resource(pending);
    commands.queue(|world: &mut World| {
        jackdaw_editor_core::open_window_in_default_area_if_absent(world, PANEL)
    });
    OperatorResult::Finished
}

#[cfg(feature = "jdext")]
#[unsafe(no_mangle)]
pub fn jackdaw_extension_ctor() -> Box<dyn JackdawExtension> {
    Box::new(AnimationGraphExtension)
}
