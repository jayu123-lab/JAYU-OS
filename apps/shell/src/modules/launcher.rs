//! The launcher at the bottom of the screen. Typing searches the Start
//! menu's apps; a leading `>` lists commands (calculator, wallpaper,
//! colour variant, light/dark, session actions); arithmetic shows its
//! result live.

use std::{
    cell::Cell,
    collections::HashMap,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use norbanner_config::{Config, GalleryStyle};
use norbanner_core::{calc, fuzzy, geom::Rect, sdf::Blob};
use norbanner_shell::{apps::App, icons::IconImage, session};

use super::categories::{self, Category};
use crate::{
    actions::Action,
    icons,
    render::paint::TextStyle,
    state,
    strings::text,
    ui::{Ctx, Ui},
};

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    App(String),
    Calc(String),
    /// Puts this text in the search field (e.g. `>wallpaper `).
    Complete(String),
    Run(Action),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub kind: Kind,
    pub title: String,
    pub subtitle: String,
    pub glyph: char,
    pub preview: Option<Arc<norbanner_shell::icons::IconImage>>,
    /// A command's id, shown as what to type (`>neon`); empty otherwise.
    pub tag: &'static str,
    /// A command's group (appearance, desktop, tools, session, ending the
    /// session), for the dividers and colours; 0 otherwise.
    pub group: u8,
}

#[derive(Default)]
pub struct LauncherState {
    pub query: String,
    pub selected: usize,
    pub first: usize,
    pub items: Vec<Item>,
    /// Nothing typed: the home view (greeting, shortcuts, frequent apps
    /// as a grid) instead of a result list.
    pub home: bool,
    /// What the home view shows below the pinned apps.
    pub view: View,
    /// The apps by category, the categories in display order, empty ones
    /// left out.
    pub categories: Vec<(Category, Vec<Item>)>,
    /// The home view's grid: the most launched apps, then alphabetical.
    pub pinned: Vec<Item>,
    /// The home view's app list: "Most used", then every app under its
    /// letter.
    pub list: Vec<Row>,
    /// The first row of `list` shown.
    pub list_first: usize,
    /// Ids of the apps pinned to Windows' taskbar: the grid starts with
    /// them.
    pub taskbar: Vec<String>,
    /// How much Windows has seen each app used (runs and minutes in
    /// focus), by app id.
    pub windows_usage: std::collections::HashMap<String, u32>,
    /// How many times each app was opened from the launcher.
    usage: std::collections::HashMap<String, u32>,
    usage_loaded: bool,
    /// Wallpaper previews, kept between searches so a keystroke does not
    /// decode every file again.
    wallpaper_previews: std::collections::HashMap<PathBuf, Arc<norbanner_shell::icons::IconImage>>,
    pending_wallpaper_previews: std::collections::HashSet<PathBuf>,
    gallery_selected_changed: Option<std::time::Instant>,
    /// The wallpaper command shows its slider instead of the list.
    pub slider: bool,
    /// Where the slider is now (it glides towards `selected`) and when it
    /// was last drawn.
    pub slide: Cell<(f32, Option<Instant>)>,
    /// The wallpapers' pictures for the slider, by path; `None` while one
    /// loads (or could not be read).
    pub thumbs: HashMap<PathBuf, Option<Arc<IconImage>>>,
    /// The wallpaper set now, marked in the slider.
    pub current_wall: Option<PathBuf>,
    /// What the last command is doing or did, and since when.
    pub status: Option<(Status, Instant)>,
}

/// What a command is doing or did, shown over the bottom of the launcher.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Working(String),
    Done(String),
    Failed(String),
}

/// How long a finished command's status stays.
pub const STATUS_SHOWN: Duration = Duration::from_millis(2600);

/// The home view: pinned apps over the categories, one category's apps,
/// or every app A–Z.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Categories,
    Category(usize),
    List,
}

/// A row of the home view's app list.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Header(String),
    App(Item),
}

/// Columns and rows of the home view's app grid.
pub const GRID_COLUMNS: usize = 6;
pub const GRID_ROWS: usize = 2;
/// Columns of a category's app grid.
pub const CATEGORY_COLUMNS: usize = 6;
/// Help files, manuals, uninstallers and websites Start lists beside the
/// apps they belong to.
fn is_helper(name: &str) -> bool {
    let name = norbanner_core::fuzzy::fold(name);
    [
        "help",
        "ayuda",
        "aide",
        "ajuda",
        "uninstall",
        "desinstal",
        "readme",
        "leame",
        "lisezmoi",
        "manual",
        "documentation",
        "documentacion",
        "website",
        "sitio web",
        "release notes",
        "notas de la version",
        "license",
        "licencia",
        "faq",
        "what's new",
        "novedades",
    ]
    .iter()
    .any(|word| name.contains(word))
}

/// Apps most people open often, to fill the grid before any record of use.
fn is_well_known(id: &str) -> bool {
    let id = id.to_ascii_lowercase();
    [
        "microsoft.windows.explorer",
        "immersivecontrolpanel",
        "microsoft.windowsstore",
        "windowscalculator",
        "microsoft.windows.photos",
        "windowsnotepad",
        "windowsterminal",
        "msedge",
        "chrome",
        "firefox",
        "spotify",
        "discord",
        "steam",
        "whatsapp",
        "telegram",
        "vscode",
        "visualstudiocode",
        "winword",
        "excel",
        "powerpnt",
        "outlook",
        "msteams",
        "paint",
        "screensketch",
        "windowscamera",
    ]
    .iter()
    .any(|token| id.contains(token))
}

/// Rows in the "Most used" part of the app list.
const MOST_USED: usize = 5;

fn usage_path() -> std::path::PathBuf {
    norbanner_config::data_dir().join("launches.json")
}

fn command(name: &str, desc: &str, glyph: char, kind: Kind) -> Item {
    Item {
        kind,
        title: name.to_string(),
        subtitle: desc.to_string(),
        glyph,
        preview: None,
        tag: "",
        group: 0,
    }
}

impl LauncherState {
    pub fn set_status(&mut self, status: Status) {
        self.status = Some((status, Instant::now()));
    }

    /// Whether something in it moves on its own now (frames are needed):
    /// the slider gliding, or a command's status.
    pub fn animating(&self, now: Instant) -> bool {
        let gliding = self.slider && (self.slide.get().0 - self.selected as f32).abs() > 0.001;
        let status = self.status.as_ref().is_some_and(|(status, since)| {
            matches!(status, Status::Working(_))
                || now.saturating_duration_since(*since) < STATUS_SHOWN + Duration::from_millis(300)
        });
        gliding || status
    }

    /// The wallpapers near the slider's selection whose pictures are still
    /// to be read; they are marked as loading.
    pub fn thumbs_wanted(&mut self) -> Vec<PathBuf> {
        if !self.slider {
            return Vec::new();
        }
        let from = self.selected.saturating_sub(3);
        let wanted: Vec<PathBuf> = self
            .items
            .iter()
            .skip(from)
            .take(7)
            .filter_map(|item| match &item.kind {
                Kind::Run(Action::SetWallpaper(path)) if !self.thumbs.contains_key(path) => {
                    Some(path.clone())
                }
                _ => None,
            })
            .collect();
        for path in &wanted {
            self.thumbs.insert(path.clone(), None);
        }
        wanted
    }

    pub fn clear(&mut self) {
        self.view = View::Categories;
        self.list_first = 0;
        self.query.clear();
        self.selected = 0;
        self.first = 0;
    }

    pub fn type_text(&mut self, text: &str) {
        self.query.push_str(text);
        self.selected = 0;
        self.first = 0;
    }

    pub fn backspace(&mut self, word: bool) {
        if word {
            let trimmed = self.query.trim_end().len();
            self.query.truncate(trimmed);
            let cut = self
                .query
                .rfind(|c: char| c.is_whitespace() || c == '>')
                .map_or(0, |i| i + 1);
            self.query.truncate(cut);
        } else {
            self.query.pop();
        }
        self.selected = 0;
        self.first = 0;
    }

    pub fn move_selection(&mut self, delta: i32, shown: usize) {
        if self.items.is_empty() {
            return;
        }
        let last = self.items.len() as i32 - 1;
        self.selected = (self.selected as i32 + delta).clamp(0, last) as usize;
        if self.selected < self.first {
            self.first = self.selected;
        } else if self.selected >= self.first + shown {
            self.first = self.selected + 1 - shown;
        }
    }

    pub fn is_wallpaper_gallery(&self) -> bool {
        self.items
            .first()
            .is_some_and(|item| matches!(&item.kind, Kind::Run(Action::SetWallpaper(_))))
    }

    /// Moves through the wallpaper cards and keeps the selected card in
    /// the four-card window.
    pub fn move_gallery(&mut self, delta: i32) {
        self.move_selection(delta, 4);
        self.gallery_selected_changed = Some(std::time::Instant::now());
    }

    pub fn gallery_selected_scale(
        &self,
        now: std::time::Instant,
        style: GalleryStyle,
        animation: bool,
    ) -> f32 {
        let target = match style {
            GalleryStyle::Minimal => 1.035,
            GalleryStyle::Cinematic => 1.10,
            GalleryStyle::Neon => 1.12,
        };
        if !animation {
            return target;
        }
        let Some(changed) = self.gallery_selected_changed else {
            return target;
        };
        let elapsed = now.saturating_duration_since(changed).as_secs_f32();
        let progress = (elapsed / 0.18).clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - progress).powi(3);
        1.0 + (target - 1.0) * eased
    }

    pub fn gallery_selected_lift(
        &self,
        now: std::time::Instant,
        style: GalleryStyle,
        animation: bool,
    ) -> f32 {
        let target = match style {
            GalleryStyle::Minimal => 0.0,
            GalleryStyle::Cinematic => 5.0,
            GalleryStyle::Neon => 3.0,
        };
        if !animation {
            return target;
        }
        let Some(changed) = self.gallery_selected_changed else {
            return target;
        };
        let elapsed = now.saturating_duration_since(changed).as_secs_f32();
        let progress = (elapsed / 0.22).clamp(0.0, 1.0);
        target * (1.0 - (1.0 - progress).powi(3))
    }

    pub fn scroll(&mut self, delta: i32, shown: usize) {
        let max_first = self.items.len().saturating_sub(shown) as i32;
        self.first = (self.first as i32 + delta).clamp(0, max_first) as usize;
        self.selected = self
            .selected
            .clamp(self.first, self.first + shown.saturating_sub(1));
    }

    /// Counts a launch of `id`, so it rises among the frequent apps.
    pub fn record(&mut self, id: &str) {
        self.load_usage();
        *self.usage.entry(id.to_string()).or_insert(0) += 1;
        if let Ok(text) = serde_json::to_string(&self.usage) {
            let path = usage_path();
            if let Some(folder) = path.parent() {
                let _ = std::fs::create_dir_all(folder);
            }
            let _ = std::fs::write(path, text);
        }
    }

    fn load_usage(&mut self) {
        if self.usage_loaded {
            return;
        }
        self.usage_loaded = true;
        if let Ok(text) = std::fs::read_to_string(usage_path()) {
            self.usage = serde_json::from_str(&text).unwrap_or_default();
        }
    }

    /// Builds the home view: the grid, "Most used" and the A–Z list.
    fn build_home(&mut self, apps: &[App]) {
        self.load_usage();
        let item = |app: &App| Item {
            kind: Kind::App(app.id.clone()),
            title: app.name.clone(),
            subtitle: String::new(),
            glyph: icons::APPS,
            preview: None,
            tag: "",
            group: 0,
        };
        let mut alphabetical: Vec<&App> = apps.iter().collect();
        alphabetical.sort_by_key(|app| app.name.to_lowercase());
        // Launches from here weigh more than Windows' record of runs and
        // minutes in focus.
        let score = |app: &&App| {
            self.usage.get(&app.id).copied().unwrap_or(0) * 5
                + self.windows_usage.get(&app.id).copied().unwrap_or(0)
        };
        let pins: Vec<&App> = self
            .taskbar
            .iter()
            .filter_map(|id| apps.iter().find(|app| &app.id == id))
            .collect();
        let is_pin = |app: &&App| pins.iter().any(|p| p.id == app.id);
        let mut used: Vec<&App> = alphabetical
            .iter()
            .copied()
            .filter(|a| score(a) > 0 && !is_helper(&a.name))
            .collect();
        used.sort_by_key(|app| std::cmp::Reverse(score(app)));
        // "Most used" leaves out the pins, which lead the grid anyway.
        let most: Vec<&App> = used
            .iter()
            .copied()
            .filter(|a| !is_pin(a))
            .take(MOST_USED)
            .collect();
        // The grid: the taskbar's pins, then what is used most, then well
        // known apps, then the rest; never help files or uninstallers.
        let mut pinned: Vec<&App> = pins.clone();
        let well_known = alphabetical
            .iter()
            .copied()
            .filter(|a| is_well_known(&a.id));
        let rest = alphabetical.iter().copied().filter(|a| !is_helper(&a.name));
        for app in used
            .iter()
            .copied()
            .filter(|a| !most.iter().any(|m| m.id == a.id))
            .chain(well_known)
            .chain(rest)
        {
            if pinned.len() >= GRID_COLUMNS * GRID_ROWS {
                break;
            }
            if !pinned.iter().any(|p| p.id == app.id) {
                pinned.push(app);
            }
        }
        self.pinned = pinned.into_iter().map(item).collect();
        let mut list = Vec::new();
        if !most.is_empty() {
            list.push(Row::Header(text().most_used.to_string()));
            list.extend(most.into_iter().map(|a| Row::App(item(a))));
        }
        let mut letter = String::new();
        // Help files and uninstallers stay reachable by searching.
        for app in alphabetical.into_iter().filter(|a| !is_helper(&a.name)) {
            let first = app
                .name
                .chars()
                .next()
                .filter(|c| c.is_alphabetic())
                .map_or("#".to_string(), |c| c.to_uppercase().collect());
            if first != letter {
                letter = first.clone();
                list.push(Row::Header(first));
            }
            list.push(Row::App(item(app)));
        }
        self.list = list;
        self.list_first = self.list_first.min(self.list.len().saturating_sub(1));
        // Categories: most used first inside each.
        let mut ranked: Vec<&App> = apps.iter().filter(|a| !is_helper(&a.name)).collect();
        ranked.sort_by_key(|app| (std::cmp::Reverse(score(app)), app.name.to_lowercase()));
        self.categories = categories::ALL
            .iter()
            .map(|&category| {
                let items: Vec<Item> = ranked
                    .iter()
                    .copied()
                    .filter(|app| categories::classify(&app.name, &app.id) == category)
                    .map(item)
                    .collect();
                (category, items)
            })
            .filter(|(_, items)| !items.is_empty())
            .collect();
    }

    /// Scrolls the A–Z list, or a category's grid, by `delta` rows.
    pub fn scroll_list(&mut self, delta: i32) {
        let rows = match self.view {
            View::Categories => 0,
            View::List => self.list.len(),
            View::Category(i) => self
                .categories
                .get(i)
                .map_or(0, |(_, items)| items.len().div_ceil(CATEGORY_COLUMNS)),
        };
        let last = rows.saturating_sub(1) as i32;
        self.list_first = (self.list_first as i32 + delta).clamp(0, last) as usize;
    }

    /// Shows `view` in the home view, from its top.
    pub fn show(&mut self, view: View) {
        self.view = view;
        self.list_first = 0;
    }

    /// Moves the selection on the home grid.
    pub fn move_grid(&mut self, dx: i32, dy: i32) {
        if self.items.is_empty() {
            return;
        }
        let last = self.items.len() as i32 - 1;
        let next = self.selected as i32 + dx + dy * GRID_COLUMNS as i32;
        self.selected = next.clamp(0, last) as usize;
    }

    /// Rebuilds the rows for the current query.
    pub fn refresh(&mut self, apps: &[App], config: &Config) {
        let prefix = config.launcher.action_prefix.as_str();
        let query = self.query.clone();
        self.home = query.trim().is_empty();
        if self.home {
            // Back home (the drawer opened again, or the query was erased)
            // after `>wallpaper `: the apps are not slides.
            self.leave_slider();
            self.build_home(apps);
            self.items = self.pinned.clone();
            self.selected = self.selected.min(self.items.len().saturating_sub(1));
            self.first = 0;
            return;
        }
        self.items =
            if let Some(rest) = query.strip_prefix(prefix) {
                commands(rest, config, &self.wallpaper_previews)
            } else {
                let mut items = Vec::new();
                if config.launcher.enable_calculator && calc::looks_like_math(&query) {
                    items.push(calc_item(&query));
                }
                let web = Item {
                    kind: Kind::Run(Action::WebSearch(query.trim().to_string())),
                    title: text().search_web.replace("{}", query.trim()),
                    subtitle: String::new(),
                    glyph: icons::TRAVEL_EXPLORE,
                    preview: None,
                    tag: "",
                    group: 0,
                };
                items.extend(fuzzy::rank(&query, apps, |a| &a.search).into_iter().map(
                    |(app, _)| Item {
                        kind: Kind::App(app.id.clone()),
                        title: app.name.clone(),
                        subtitle: String::new(),
                        glyph: icons::APPS,
                        preview: None,
                        tag: "",
                        group: 0,
                    },
                ));
                items.push(web);
                items
            };
        let shown = config.launcher.max_shown as usize;
        self.selected = self.selected.min(self.items.len().saturating_sub(1));
        self.first = self.first.min(self.items.len().saturating_sub(shown));
        // The wallpaper command: a slider, starting on the wallpaper set now.
        let slider = !self.items.is_empty()
            && query
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with("wallpaper "))
            && self
                .items
                .iter()
                .all(|item| matches!(item.kind, Kind::Run(Action::SetWallpaper(_))));
        if slider && !self.slider {
            self.current_wall = norbanner_shell::wallpaper::current();
            if let Some(index) = self.items.iter().position(|item| {
                matches!(&item.kind, Kind::Run(Action::SetWallpaper(p)) if Some(p) == self.current_wall.as_ref())
            }) {
                self.selected = index;
            }
            self.slide.set((self.selected as f32, None));
        }
        if !slider {
            self.leave_slider();
        }
        self.slider = slider;
    }

    /// Done with the wallpaper slider: its pictures go, and the home view
    /// or the results draw as themselves again.
    fn leave_slider(&mut self) {
        if !self.slider {
            return;
        }
        for path in self.thumbs.keys() {
            crate::render::paint::forget_image(state::image_key(&format!(
                "wallthumb:{}",
                path.display()
            )));
        }
        self.thumbs.clear();
        self.slider = false;
    }

    /// Paths whose previews are not cached yet. Marking them pending keeps
    /// repeated refreshes from starting duplicate decode workers.
    pub fn wallpaper_preview_paths(&mut self) -> Vec<PathBuf> {
        self.items
            .iter()
            .filter_map(|item| {
                let Kind::Run(Action::SetWallpaper(path)) = &item.kind else {
                    return None;
                };
                (item.preview.is_none() && !self.pending_wallpaper_previews.contains(path)).then(
                    || {
                        self.pending_wallpaper_previews.insert(path.clone());
                        path.clone()
                    },
                )
            })
            .collect()
    }

    /// Adds a completed preview and updates any matching visible item.
    pub fn wallpaper_preview_arrived(
        &mut self,
        path: PathBuf,
        image: norbanner_shell::icons::IconImage,
    ) {
        self.pending_wallpaper_previews.remove(&path);
        let image = Arc::new(image);
        self.wallpaper_previews.insert(path.clone(), image.clone());
        for item in &mut self.items {
            if matches!(&item.kind, Kind::Run(Action::SetWallpaper(item_path)) if item_path == &path)
            {
                item.preview = Some(image.clone());
            }
        }
    }

    pub fn wallpaper_preview_failed(&mut self, path: PathBuf) {
        self.pending_wallpaper_previews.remove(&path);
    }

    /// What running row `index` does: an action for the app, or `None`
    /// when it only changed the query (the caller refreshes).
    pub fn run(&mut self, index: usize, config: &Config) -> Option<Action> {
        let item = self.items.get(index)?.clone();
        match item.kind {
            Kind::App(id) => Some(Action::Launch(id)),
            Kind::Calc(result) => Some(Action::CopyText(result)),
            Kind::Complete(text) => {
                self.query = format!("{}{text}", config.launcher.action_prefix);
                self.selected = 0;
                self.first = 0;
                None
            }
            Kind::Run(action) => Some(action),
        }
    }
}

fn calc_item(expression: &str) -> Item {
    let result = calc::eval(expression).map(calc::format).unwrap_or_default();
    Item {
        kind: Kind::Calc(result.clone()),
        title: format!("{} = {result}", expression.trim()),
        subtitle: text().copy_result.to_string(),
        glyph: icons::CALCULATE,
        preview: None,
        tag: "",
        group: 0,
    }
}

fn commands(
    rest: &str,
    config: &Config,
    wallpaper_previews: &std::collections::HashMap<PathBuf, Arc<norbanner_shell::icons::IconImage>>,
) -> Vec<Item> {
    let s = text();
    let (name, argument) = rest.split_once(' ').unwrap_or((rest, ""));
    match name {
        "calc" if rest.contains(' ') => {
            return if argument.trim().is_empty() {
                vec![command(
                    s.calculator,
                    s.action_calc_desc,
                    icons::CALCULATE,
                    Kind::Complete("calc ".into()),
                )]
            } else {
                vec![calc_item(argument)]
            };
        }
        "wallpaper" if rest.contains(' ') => {
            return wallpapers(argument, config, wallpaper_previews);
        }
        "variant" if rest.contains(' ') => {
            return norbanner_theme::Variant::ALL
                .iter()
                .filter(|v| {
                    fuzzy::score(&fuzzy::fold(argument.trim()), &fuzzy::fold(v.id())).is_some()
                })
                .map(|v| Item {
                    kind: Kind::Run(Action::SetVariant(v.id().to_string())),
                    title: v.id().to_string(),
                    subtitle: if config.theme.variant == v.id() {
                        "✓".into()
                    } else {
                        String::new()
                    },
                    glyph: icons::PALETTE,
                    preview: None,
                    tag: "",
                    group: 0,
                })
                .collect();
        }
        _ => {}
    }
    // Grouped: 1 appearance, 2 desktop, 3 tools, 4 session, 5 ending the
    // session (drawn in the error colour). Ids in English work in every
    // language ("wall", "shut").
    let all = [
        (
            "dark",
            1,
            command(
                s.action_dark,
                s.action_dark_desc,
                icons::DARK_MODE,
                Kind::Run(Action::SetMode(true)),
            ),
        ),
        (
            "light",
            1,
            command(
                s.action_light,
                s.action_light_desc,
                icons::LIGHT_MODE,
                Kind::Run(Action::SetMode(false)),
            ),
        ),
        (
            "wallpaper",
            1,
            command(
                s.action_wallpaper,
                s.action_wallpaper_desc,
                icons::WALLPAPER,
                Kind::Complete("wallpaper ".into()),
            ),
        ),
        (
            "variant",
            1,
            command(
                s.action_variant,
                s.action_variant_desc,
                icons::PALETTE,
                Kind::Complete("variant ".into()),
            ),
        ),
        (
            "neon",
            1,
            command(
                crate::strings::word("neon_frame"),
                crate::strings::word(if config.appearance.neon_frame {
                    "neon_turn_off"
                } else {
                    "neon_turn_on"
                }),
                icons::BRIGHTNESS_HIGH,
                Kind::Run(Action::ToggleNeon),
            ),
        ),
        (
            "widgets",
            2,
            command(
                s.action_desktop,
                s.action_desktop_desc,
                icons::SCHEDULE,
                Kind::Run(Action::Desk(crate::actions::Desk::Edit(true))),
            ),
        ),
        (
            "calc",
            3,
            command(
                s.action_calc,
                s.action_calc_desc,
                icons::CALCULATE,
                Kind::Complete("calc ".into()),
            ),
        ),
        (
            "settings",
            3,
            command(
                s.action_settings,
                s.action_settings_desc,
                icons::SETTINGS,
                Kind::Run(Action::OpenSettings),
            ),
        ),
        (
            "lock",
            4,
            command(
                s.action_lock,
                s.action_lock_desc,
                icons::LOCK,
                Kind::Run(Action::Session(session::Action::Lock)),
            ),
        ),
        (
            "sleep",
            4,
            command(
                s.action_sleep,
                s.action_sleep_desc,
                icons::BEDTIME,
                Kind::Run(Action::Session(session::Action::Sleep)),
            ),
        ),
        (
            "logout",
            5,
            command(
                s.action_logout,
                s.action_logout_desc,
                icons::LOGOUT,
                Kind::Run(Action::Session(session::Action::Logout)),
            ),
        ),
        (
            "reboot",
            5,
            command(
                s.action_reboot,
                s.action_reboot_desc,
                icons::RESTART_ALT,
                Kind::Run(Action::Session(session::Action::Reboot)),
            ),
        ),
        (
            "shutdown",
            5,
            command(
                s.action_shutdown,
                s.action_shutdown_desc,
                icons::POWER_SETTINGS_NEW,
                Kind::Run(Action::Session(session::Action::Shutdown)),
            ),
        ),
        (
            "windows",
            5,
            command(
                crate::strings::word("return_windows"),
                crate::strings::word("return_windows_desc"),
                icons::LOGOUT,
                Kind::Run(Action::ReturnToWindows),
            ),
        ),
        (
            "quit",
            5,
            command(
                s.action_quit,
                s.action_quit_desc,
                icons::CLOSE,
                Kind::Run(Action::Quit),
            ),
        ),
    ];
    let query = fuzzy::fold(rest.trim());
    let mut ranked: Vec<(i32, Item)> = all
        .into_iter()
        .filter_map(|(id, group, mut item)| {
            let by_name = fuzzy::score(&query, &fuzzy::fold(&item.title));
            let by_id = fuzzy::score(&query, id);
            item.tag = id;
            item.group = group;
            by_name.max(by_id).map(|score| (score, item))
        })
        .collect();
    if !query.is_empty() {
        ranked.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    }
    ranked.into_iter().map(|(_, item)| item).collect()
}

fn wallpapers(
    filter: &str,
    config: &Config,
    previews: &std::collections::HashMap<PathBuf, Arc<norbanner_shell::icons::IconImage>>,
) -> Vec<Item> {
    let Some(folder) = norbanner_shell::wallpaper::folder(&config.paths.wallpaper_dir) else {
        return vec![command(
            text().no_wallpapers,
            "",
            icons::IMAGE,
            Kind::Complete("wallpaper ".into()),
        )];
    };
    let query = fuzzy::fold(filter.trim());
    let files: Vec<PathBuf> = norbanner_shell::wallpaper::list(&folder);
    if files.is_empty() {
        return vec![command(
            text().no_wallpapers,
            "",
            icons::IMAGE,
            Kind::Complete("wallpaper ".into()),
        )];
    }
    files
        .into_iter()
        .filter_map(|path| {
            let name = path.file_stem()?.to_string_lossy().to_string();
            fuzzy::score(&query, &fuzzy::fold(&name))?;
            let preview = previews.get(&path).cloned();
            Some(Item {
                kind: Kind::Run(Action::SetWallpaper(path.clone())),
                title: name,
                subtitle: path.display().to_string(),
                glyph: icons::IMAGE,
                preview,
                tag: "",
                group: 0,
            })
        })
        .collect()
}

// ---- The start menu -------------------------------------------------------
//
// Frosted glass, one column, compact:
//
// ┌──────────────────────────────────────────────────────┐
// │ [ 🔍 Search apps and commands                      ] │
// │ Pinned                                               │
// │  ▣    ▣    ▣    ▣    ▣    ▣                          │
// │  ▣    ▣    ▣    ▣    ▣    ▣                          │
// │ All                          [ Categories | A–Z ]    │
// │ ┌──────┐ ┌──────┐ ┌──────┐ ┌──────┐                  │
// │ │ ▣ ▣  │ │ ▣ ▣  │ │ ▣ ▣  │ │ ▣ ▣  │  a category: its │
// │ │ ▣ +5 │ │ ▣ ▣  │ │ ▣    │ │ ▣ ▣  │  first apps and  │
// │ └Games─┘ └──────┘ └──────┘ └──────┘  how many more   │
// │ ┌──────┐ ┌──────┐ ┌──────┐ ┌──────┐                  │
// │ └──────┘ └──────┘ └──────┘ └──────┘                  │
// ├──────────────────────────────────────────────────────┤
// │ (●) Name                    ✂  📋  ☺ │ 📁  ⚙  ⏻      │
// └──────────────────────────────────────────────────────┘
//
// A category opens in place as a grid; "A–Z" lists every app; typing
// shows the matches instead.

/// Sizes shared by `size`, `backdrop` and `draw`.
struct Metrics {
    d: f32,
    width: f32,
    height: f32,
    pad: f32,
    search: f32,
    title: f32,
    cell_h: f32,
    icon: f32,
    tile_h: f32,
    gap: f32,
    strip: f32,
    row: f32,
    header: f32,
}

fn metrics(ui: &Ctx) -> Metrics {
    let d = ui.t.bar_inner / 44.0;
    let pad = 22.0 * d;
    let search = 42.0 * d;
    let title = 34.0 * d;
    let cell_h = 84.0 * d;
    let tile_h = 118.0 * d;
    let gap = 10.0 * d;
    let strip = 60.0 * d;
    let width = 640.0 * d;
    let height = pad
        + search
        + 8.0 * d
        + title
        + cell_h * GRID_ROWS as f32
        + 6.0 * d
        + title
        + tile_h * 2.0
        + gap
        + pad
        + strip;
    Metrics {
        d,
        width,
        height,
        pad,
        search,
        title,
        cell_h,
        icon: 36.0 * d,
        tile_h,
        gap,
        strip,
        row: 44.0 * d,
        header: 28.0 * d,
    }
}

/// The same size whatever is shown, so the drawer never jumps.
pub fn size(ui: &Ctx, launcher: &LauncherState) -> (f32, f32) {
    let m = metrics(ui);
    if launcher.is_wallpaper_gallery() {
        return (640.0 * m.d, 300.0 * m.d);
    }
    (m.width, m.height)
}

/// Over the glass (drawn by the surface shader), which keeps one tone
/// throughout: a hairline above the bottom strip.
pub fn backdrop(ui: &mut Ui, blob: Blob, content: Rect) {
    let pal = *ui.pal;
    let m = metrics(&ui.ctx());
    let strip_y = content.bottom() - m.strip;
    if strip_y > blob.rect.y {
        ui.p.rect(
            Rect::new(blob.rect.x, strip_y, blob.rect.w, 1.0),
            0.0,
            pal.outline_variant.with_alpha(0.5),
        );
    }
}

pub fn draw(ui: &mut Ui, rect: Rect, launcher: &LauncherState) {
    let ctx = ui.ctx();
    let m = metrics(&ctx);
    let inner = Rect::new(
        rect.x + m.pad,
        rect.y + m.pad,
        rect.w - m.pad * 2.0,
        rect.h - m.pad - m.strip,
    );
    let wallpaper_gallery = launcher.is_wallpaper_gallery();
    let search = if wallpaper_gallery {
        Rect::new(inner.x, inner.bottom() - m.search, inner.w, m.search)
    } else {
        Rect::new(inner.x, inner.y, inner.w, m.search)
    };
    search_field(ui, search, launcher);
    let body = if wallpaper_gallery {
        Rect::new(inner.x, inner.y, inner.w, search.y - inner.y - 8.0 * m.d)
    } else {
        Rect::new(
            inner.x,
            search.bottom() + 8.0 * m.d,
            inner.w,
            inner.bottom() - search.bottom() - 8.0 * m.d - m.pad,
        )
    };
    if wallpaper_gallery {
        results(ui, body, &m, launcher);
    } else if launcher.slider {
        wallpaper_slider(ui, body, &m, launcher);
    } else if !launcher.home {
        results(ui, body, &m, launcher);
    } else {
        match launcher.view {
            View::Categories => {
                let pinned_h = m.title + m.cell_h * GRID_ROWS as f32;
                pinned(
                    ui,
                    Rect::new(body.x, body.y, body.w, pinned_h),
                    &m,
                    launcher,
                );
                let rest = Rect::new(
                    body.x,
                    body.y + pinned_h + 6.0 * m.d,
                    body.w,
                    body.h - pinned_h - 6.0 * m.d,
                );
                category_tiles(ui, rest, &m, launcher);
            }
            View::Category(index) => category_view(ui, body, &m, launcher, index),
            View::List => list_view(ui, body, &m, launcher),
        }
    }
    strip(
        ui,
        Rect::new(
            rect.x + m.pad,
            rect.bottom() - m.strip,
            rect.w - m.pad * 2.0,
            m.strip,
        ),
        &m,
    );
    status(
        ui,
        Rect::new(inner.x, body.bottom(), inner.w, m.pad),
        &m,
        launcher,
    );
}

/// The last command's status, a pill over the bottom of the launcher: a
/// spinner while it works, then a tick (or a warning) that fades.
fn status(ui: &mut Ui, area: Rect, m: &Metrics, launcher: &LauncherState) {
    let Some((status, since)) = &launcher.status else {
        return;
    };
    let t = *ui.t;
    let pal = *ui.pal;
    let age = ui.now.saturating_duration_since(*since).as_secs_f32();
    let (label, glyph, colour) = match status {
        Status::Working(label) => (label, None, pal.primary),
        Status::Done(label) => (label, Some(icons::CHECK), pal.primary),
        Status::Failed(label) => (label, Some(icons::ERROR), pal.error),
    };
    let shown = STATUS_SHOWN.as_secs_f32();
    let fade = if glyph.is_some() {
        (1.0 - (age - shown) / 0.3).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let appear = (age / 0.18).clamp(0.0, 1.0);
    let alpha = fade * appear;
    if alpha <= 0.0 {
        return;
    }
    let style = TextStyle::new(t.font.small).weight(600.0);
    let (tw, _) = ui.p.measure(label, style);
    let h = 30.0 * m.d;
    let w = tw + h + 26.0 * m.d;
    let pill = Rect::new(
        area.x + (area.w - w) / 2.0,
        area.y + (area.h - h) / 2.0 + (1.0 - appear) * 6.0,
        w,
        h,
    );
    let before = ui.p.opacity;
    ui.p.opacity = before * alpha;
    ui.p.glow(pill, h / 2.0, pal.shadow.with_alpha(0.35), 10.0);
    ui.p.rect(pill, h / 2.0, pal.surface_container_high);
    ui.p.outline(pill, h / 2.0, 1.0, colour.with_alpha(0.45));
    let (icx, cy) = (pill.x + h * 0.62, pill.y + h / 2.0);
    match glyph {
        Some(glyph) => ui.p.icon(glyph, icx, cy, h * 0.55, 1.0, colour),
        None => {
            // A spinner: an arc going round.
            let turn = age * std::f32::consts::TAU * 1.2;
            ui.p.arc(icx, cy, h * 0.22, turn, 4.2, 2.2 * m.d, colour);
        }
    }
    ui.p.text(
        label,
        Rect::new(pill.x + h * 1.05, pill.y, tw + 8.0, h),
        style,
        pal.on_surface,
    );
    ui.p.opacity = before;
}

/// The wallpaper command: the folder's wallpapers as a slider of little
/// desktops (the bar and the frame drawn over each, as they will look),
/// the chosen one in the middle, its neighbours smaller at the sides. A
/// click on a neighbour (or ←/→, the wheel) brings it to the middle; a
/// click on the middle one, Enter or Apply sets it.
fn wallpaper_slider(ui: &mut Ui, area: Rect, m: &Metrics, launcher: &LauncherState) {
    let t = *ui.t;
    let pal = *ui.pal;
    let s = crate::strings::word;
    let count = launcher.items.len();
    // Glide towards the selection, the same speed at any frame rate.
    let now = ui.now;
    let target = launcher.selected as f32;
    let (mut pos, last) = launcher.slide.get();
    match last {
        Some(last) => {
            let dt = now.saturating_duration_since(last).as_secs_f32().min(0.1);
            pos += (target - pos) * (1.0 - (-dt * 11.0).exp());
            if (target - pos).abs() < 0.002 {
                pos = target;
            }
        }
        None => pos = target,
    }
    launcher.slide.set((pos, Some(now)));
    ui.scroll(area, Action::LauncherSelect(usize::MAX));

    // The selection's name, where it is in the list, and "Current".
    let head = 26.0 * m.d;
    let item = &launcher.items[launcher.selected];
    let selected_path = match &item.kind {
        Kind::Run(Action::SetWallpaper(path)) => Some(path.clone()),
        _ => None,
    };
    let current = selected_path.is_some() && selected_path == launcher.current_wall;
    let counter = format!("{} / {count}", launcher.selected + 1);
    let small = TextStyle::new(t.font.small).weight(600.0);
    let (cw, _) = ui.p.measure(&counter, small);
    ui.p.text(
        &item.title,
        Rect::new(area.x, area.y, area.w - cw - 12.0, head),
        TextStyle::new(t.font.smaller).weight(650.0),
        pal.on_surface,
    );
    ui.p.text(
        &counter,
        Rect::new(area.right() - cw, area.y, cw + 2.0, head),
        small,
        pal.on_surface_variant,
    );

    // The little desktops.
    let foot = 44.0 * m.d;
    let stage = Rect::new(
        area.x,
        area.y + head + 6.0 * m.d,
        area.w,
        area.h - head - foot - 12.0 * m.d,
    );
    let aspect = ui
        .state
        .wallpaper
        .as_ref()
        .map_or(16.0 / 9.0, |(_, image)| {
            image.width.max(1) as f32 / image.height.max(1) as f32
        })
        .clamp(1.0, 3.6);
    let card_h = stage.h.min(stage.w * 0.6 / aspect);
    let card_w = card_h * aspect;
    let (cx, cy) = stage.center();
    let spacing = card_w * 0.74;
    let mut order: Vec<usize> = (0..count)
        .filter(|&i| (i as f32 - pos).abs() < 2.6)
        .collect();
    // The far ones first, so the middle one lies on top.
    order.sort_by(|&a, &b| {
        (b as f32 - pos)
            .abs()
            .partial_cmp(&(a as f32 - pos).abs())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    ui.p.clip(Rect::new(
        area.x - m.pad,
        stage.y - 8.0,
        area.w + m.pad * 2.0,
        stage.h + 16.0,
    ));
    for i in order {
        let offset = i as f32 - pos;
        let distance = offset.abs();
        let scale = 1.0 - 0.24 * distance.min(1.6);
        let (w, h) = (card_w * scale, card_h * scale);
        let x = cx + offset.signum() * spacing * distance.powf(0.85) - w / 2.0;
        let r = Rect::new(x, cy - h / 2.0, w, h);
        let radius = 10.0 * m.d * scale;
        let fade = (1.0 - 0.38 * distance).clamp(0.0, 1.0);
        let before = ui.p.opacity;
        ui.p.opacity = before * fade;
        ui.p.glow(r, radius, pal.shadow.with_alpha(0.45), 14.0 * scale);
        let path = match &launcher.items[i].kind {
            Kind::Run(Action::SetWallpaper(path)) => Some(path),
            _ => None,
        };
        match path.and_then(|p| launcher.thumbs.get(p).cloned().flatten()) {
            Some(image) => {
                let key = state::image_key(&format!(
                    "wallthumb:{}",
                    path.map_or(String::new(), |p| p.display().to_string())
                ));
                ui.p.image(key, &image, r, radius);
            }
            None => {
                ui.p.rect(r, radius, pal.surface_container_highest);
                let turn = ui
                    .now
                    .duration_since(*SPIN.get_or_init(Instant::now))
                    .as_secs_f32()
                    * std::f32::consts::TAU;
                ui.p.arc(
                    r.center().0,
                    r.center().1,
                    12.0 * m.d * scale,
                    turn,
                    4.0,
                    2.0 * m.d,
                    pal.primary,
                );
            }
        }
        // As on the desktop: the bar and the frame around the windows.
        mock_desktop(ui, r, radius, scale);
        if i == launcher.selected {
            ui.p.outline(
                r.inset(-3.0 * m.d),
                radius + 3.0 * m.d,
                2.5 * m.d,
                pal.primary,
            );
            ui.click(r, Action::LauncherRun(i));
            if path.is_some() && path == launcher.current_wall.as_ref() {
                badge(ui, r, m, s("wall_current"));
            }
        } else {
            // Darker the farther, and a click brings it to the middle.
            ui.p.rect(r, radius, pal.scrim.with_alpha(0.25 * distance.min(1.0)));
            ui.click(r, Action::LauncherSelect(i));
        }
        ui.p.opacity = before;
    }
    ui.p.unclip();

    // Below: back, the dots (the selection a longer pill), forward, Apply.
    let fy = area.bottom() - foot;
    let arrow = 32.0 * m.d;
    let apply_label = if current {
        s("wall_current")
    } else {
        s("wall_apply")
    };
    let apply_style = TextStyle::new(t.font.small).weight(650.0);
    let (aw, _) = ui.p.measure(apply_label, apply_style);
    let apply = Rect::new(
        area.right() - aw - 40.0 * m.d,
        fy + (foot - arrow) / 2.0,
        aw + 40.0 * m.d,
        arrow,
    );
    let back = Rect::new(area.x, fy + (foot - arrow) / 2.0, arrow, arrow);
    let next = Rect::new(back.right() + 6.0 * m.d, back.y, arrow, arrow);
    for (r, glyph, delta) in [
        (back, icons::CHEVRON_LEFT, -1i32),
        (next, icons::CHEVRON_RIGHT, 1),
    ] {
        let to = launcher.selected as i32 + delta;
        let usable = to >= 0 && (to as usize) < count;
        let hovered = usable && ui.hovered(r);
        ui.p.rect(
            r,
            arrow / 2.0,
            pal.on_surface.with_alpha(if hovered { 0.14 } else { 0.07 }),
        );
        ui.p.icon(
            glyph,
            r.center().0,
            r.center().1,
            arrow * 0.62,
            1.0,
            pal.on_surface.with_alpha(if usable { 1.0 } else { 0.3 }),
        );
        if usable {
            ui.click(r, Action::LauncherSelect(to as usize));
        }
    }
    let dots_area = Rect::new(
        next.right() + 12.0 * m.d,
        fy,
        apply.x - next.right() - 24.0 * m.d,
        foot,
    );
    let shown = count.min(15);
    let first = launcher
        .selected
        .saturating_sub(shown / 2)
        .min(count - shown);
    let dot = 6.0 * m.d;
    let gap = 6.0 * m.d;
    let wide = dot * 3.2;
    let total = shown as f32 * (dot + gap) - gap + (wide - dot);
    let mut x = dots_area.x + (dots_area.w - total) / 2.0;
    for i in first..first + shown {
        let on = i == launcher.selected;
        let w = if on { wide } else { dot };
        let r = Rect::new(x, dots_area.center().1 - dot / 2.0, w, dot);
        ui.p.rect(
            r,
            dot / 2.0,
            if on {
                pal.primary
            } else {
                pal.on_surface.with_alpha(0.25)
            },
        );
        ui.click(r.inset(-3.0), Action::LauncherSelect(i));
        x += w + gap;
    }
    let hovered = !current && ui.hovered(apply);
    ui.p.rect(
        apply,
        arrow / 2.0,
        if current {
            pal.on_surface.with_alpha(0.08)
        } else if hovered {
            pal.primary.mix(pal.on_primary, 0.12)
        } else {
            pal.primary
        },
    );
    ui.p.text(
        apply_label,
        apply,
        apply_style.center(),
        if current {
            pal.on_surface_variant
        } else {
            pal.on_primary
        },
    );
    if !current {
        ui.click(apply, Action::LauncherRun(launcher.selected));
    }
}

static SPIN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

/// The shell over a little desktop: the bar on its side and the frame
/// around the windows, in proportion.
fn mock_desktop(ui: &mut Ui, r: Rect, radius: f32, scale: f32) {
    use norbanner_config::Side;
    let pal = *ui.pal;
    // A 1920-pixel-wide screen shrunk to the card.
    let k = r.w / 1920.0;
    let bar = (crate::modules::bar::width(
        ui.t.bar_inner,
        ui.config.border.thickness,
        ui.t.padding.small,
    ) * k)
        .max(4.0 * scale);
    let frame = (ui.config.border.thickness * k).max(1.5 * scale);
    let glass = pal.surface.with_alpha(0.72);
    let inner = match ui.config.bar.side {
        Side::Left => Rect::new(r.x + bar, r.y + frame, r.w - bar - frame, r.h - frame * 2.0),
        Side::Right => Rect::new(
            r.x + frame,
            r.y + frame,
            r.w - bar - frame,
            r.h - frame * 2.0,
        ),
        Side::Top => Rect::new(r.x + frame, r.y + bar, r.w - frame * 2.0, r.h - bar - frame),
        Side::Bottom => Rect::new(
            r.x + frame,
            r.y + frame,
            r.w - frame * 2.0,
            r.h - bar - frame,
        ),
    };
    let bar_rect = match ui.config.bar.side {
        Side::Left => Rect::new(r.x, r.y, bar, r.h),
        Side::Right => Rect::new(r.right() - bar, r.y, bar, r.h),
        Side::Top => Rect::new(r.x, r.y, r.w, bar),
        Side::Bottom => Rect::new(r.x, r.bottom() - bar, r.w, bar),
    };
    if ui.config.border.thickness > 0.0 {
        // The frame: the card's edge, less the windows' area.
        let edge = [
            Rect::new(r.x, r.y, r.w, inner.y - r.y),
            Rect::new(r.x, inner.bottom(), r.w, r.bottom() - inner.bottom()),
            Rect::new(r.x, inner.y, inner.x - r.x, inner.h),
            Rect::new(inner.right(), inner.y, r.right() - inner.right(), inner.h),
        ];
        ui.p.clip(r);
        for e in edge {
            ui.p.rect(e, 0.0, glass);
        }
        ui.p.unclip();
        ui.p.outline(
            inner,
            (ui.config.border.rounding * k).min(inner.h / 2.0),
            1.0,
            pal.outline_variant.with_alpha(0.6),
        );
    } else {
        ui.p.clip(r);
        ui.p.rect(bar_rect, 0.0, glass);
        ui.p.unclip();
    }
    // A few dots on the bar, for its icons.
    let (along, across) = if bar_rect.w > bar_rect.h {
        (bar_rect.w, bar_rect.h)
    } else {
        (bar_rect.h, bar_rect.w)
    };
    let dot = (across * 0.32).max(1.5);
    for n in 0..4 {
        let at = along * (0.12 + n as f32 * 0.05);
        let (x, y) = if bar_rect.w > bar_rect.h {
            (bar_rect.x + at, bar_rect.center().1)
        } else {
            (bar_rect.center().0, bar_rect.y + at)
        };
        ui.p.circle(x, y, dot / 2.0, pal.on_surface.with_alpha(0.55));
    }
    ui.p.outline(r, radius, 1.0, pal.on_surface.with_alpha(0.12));
}

/// A small label in the top-right corner of a picture.
fn badge(ui: &mut Ui, r: Rect, m: &Metrics, label: &str) {
    let pal = *ui.pal;
    let style = TextStyle::new(ui.t.font.small).weight(700.0);
    let (tw, _) = ui.p.measure(label, style);
    let h = 22.0 * m.d;
    let w = tw + h + 12.0 * m.d;
    let pill = Rect::new(r.right() - w - 8.0 * m.d, r.y + 8.0 * m.d, w, h);
    ui.p.rect(pill, h / 2.0, pal.primary);
    ui.p.icon(
        icons::CHECK,
        pill.x + h * 0.55,
        pill.center().1,
        h * 0.62,
        1.0,
        pal.on_primary,
    );
    ui.p.text(
        label,
        Rect::new(pill.x + h, pill.y, tw + 6.0, h),
        style,
        pal.on_primary,
    );
}

fn title(ui: &mut Ui, rect: Rect, text: &str) {
    let t = *ui.t;
    let pal = *ui.pal;
    ui.p.text(
        text,
        rect,
        TextStyle::new(t.font.smaller).weight(700.0),
        pal.on_surface,
    );
}

/// A title (with an icon, if any) after a "‹" button that goes back to
/// the categories.
fn back_title(ui: &mut Ui, rect: Rect, m: &Metrics, text: &str, glyph: Option<char>) {
    let t = *ui.t;
    let pal = *ui.pal;
    let side = rect.h;
    let back = Rect::new(rect.x - 6.0 * m.d, rect.y, side, side);
    ui.button(
        back,
        t.rounding.small,
        pal.on_surface,
        Action::LauncherView(View::Categories),
    );
    ui.p.icon(
        icons::CHEVRON_LEFT,
        back.center().0,
        back.center().1,
        side * 0.7,
        0.0,
        pal.on_surface,
    );
    let mut x = back.right();
    if let Some(glyph) = glyph {
        ui.p.icon(
            glyph,
            x + side * 0.4,
            rect.y + rect.h / 2.0,
            side * 0.62,
            1.0,
            pal.primary,
        );
        x += side * 0.9;
    }
    title(ui, Rect::new(x, rect.y, rect.right() - x, rect.h), text);
}

/// An app's icon (or the item's glyph) centred in `rect`.
fn item_icon(ui: &mut Ui, item: &Item, rect: Rect) {
    let pal = *ui.pal;
    if let Kind::App(id) = &item.kind
        && let Some(image) = ui.state.icons.get(id)
    {
        ui.p.image_fit(state::image_key(id), &image, rect);
        return;
    }
    let (cx, cy) = rect.center();
    ui.p.icon(item.glyph, cx, cy, rect.w * 0.8, 1.0, pal.primary);
}

/// What clicking an item does.
fn item_action(item: &Item, index: usize) -> Action {
    match &item.kind {
        Kind::App(id) => Action::LauncherApp(id.clone()),
        _ => Action::LauncherRun(index),
    }
}

/// An app as a large icon over its name (up to two lines).
fn app_cell(ui: &mut Ui, cell: Rect, m: &Metrics, item: &Item, action: Action, selected: bool) {
    let t = *ui.t;
    let pal = *ui.pal;
    let hovered = ui.hovered(cell);
    if selected {
        ui.p.rect(cell, t.rounding.small, pal.primary.with_alpha(0.16));
    } else if hovered {
        ui.p.rect(cell, t.rounding.small, pal.on_surface.with_alpha(0.07));
    }
    ui.click(cell, action);
    let icon = Rect::new(
        cell.x + (cell.w - m.icon) / 2.0,
        cell.y + 8.0 * m.d,
        m.icon,
        m.icon,
    );
    item_icon(ui, item, icon);
    ui.p.text(
        &item.title,
        Rect::new(
            cell.x + 2.0,
            icon.bottom() + 5.0 * m.d,
            cell.w - 4.0,
            t.font.small * 2.6,
        ),
        TextStyle::new(t.font.small).center().wrap(),
        pal.on_surface,
    );
}

/// The pinned apps, two rows.
fn pinned(ui: &mut Ui, area: Rect, m: &Metrics, launcher: &LauncherState) {
    let s = text();
    title(ui, Rect::new(area.x, area.y, area.w, m.title), s.pinned);
    let top = area.y + m.title;
    let cell_w = area.w / GRID_COLUMNS as f32;
    for (index, item) in launcher.pinned.iter().enumerate() {
        let cell = Rect::new(
            area.x + (index % GRID_COLUMNS) as f32 * cell_w,
            top + (index / GRID_COLUMNS) as f32 * m.cell_h,
            cell_w,
            m.cell_h,
        )
        .inset(2.0 * m.d);
        let selected = index == launcher.selected;
        app_cell(ui, cell, m, item, item_action(item, index), selected);
    }
}

/// "All" with the view switch on the right, and the category tiles.
fn category_tiles(ui: &mut Ui, area: Rect, m: &Metrics, launcher: &LauncherState) {
    let t = *ui.t;
    let pal = *ui.pal;
    let s = text();
    let head = Rect::new(area.x, area.y, area.w, m.title);
    title(ui, head, s.everything);
    // The switch: a pill with the A–Z list.
    let style = TextStyle::new(t.font.small).weight(600.0);
    let (w, _) = ui.p.measure(s.view_list, style);
    let pill_w = w + t.icon.small + 22.0 * m.d;
    let pill = Rect::new(
        head.right() - pill_w,
        head.y + head.h * 0.14,
        pill_w,
        head.h * 0.72,
    );
    ui.p.rect(
        pill,
        t.rounding.small,
        pal.surface_container_highest.with_alpha(0.6),
    );
    ui.button(
        pill,
        t.rounding.small,
        pal.on_surface,
        Action::LauncherView(View::List),
    );
    ui.p.icon(
        icons::SORT_BY_ALPHA,
        pill.x + 8.0 * m.d + t.icon.small / 2.0,
        pill.center().1,
        t.icon.small * 0.9,
        0.0,
        pal.primary,
    );
    ui.p.text(
        s.view_list,
        Rect::new(pill.x + 12.0 * m.d + t.icon.small, pill.y, w + 4.0, pill.h),
        style,
        pal.on_surface,
    );

    let top = head.bottom();
    let columns = 4;
    let tile_w = (area.w - m.gap * (columns as f32 - 1.0)) / columns as f32;
    for (index, (category, items)) in launcher.categories.iter().enumerate().take(8) {
        let tile = Rect::new(
            area.x + (index % columns) as f32 * (tile_w + m.gap),
            top + (index / columns) as f32 * (m.tile_h + m.gap),
            tile_w,
            m.tile_h,
        );
        let hovered = ui.hovered(tile);
        ui.p.rect(
            tile,
            t.rounding.medium,
            pal.surface_container_highest
                .with_alpha(if hovered { 0.75 } else { 0.5 }),
        );
        ui.click(tile, Action::LauncherView(View::Category(index)));
        // Up to four app icons, two by two; the fourth spot counts the
        // rest when there are more.
        let label_h = t.font.small * 1.9;
        let grid = Rect::new(
            tile.x + tile.w * 0.18,
            tile.y + 10.0 * m.d,
            tile.w * 0.64,
            tile.h - label_h - 14.0 * m.d,
        );
        let side = (grid.w / 2.0).min(grid.h / 2.0);
        let icon = side * 0.62;
        let more = items.len() > 4;
        for (k, item) in items.iter().take(if more { 3 } else { 4 }).enumerate() {
            let cx = grid.x + grid.w / 4.0 + (k % 2) as f32 * grid.w / 2.0;
            let cy = grid.y + side / 2.0 + (k / 2) as f32 * side;
            item_icon(
                ui,
                item,
                Rect::new(cx - icon / 2.0, cy - icon / 2.0, icon, icon),
            );
        }
        if more {
            let cx = grid.x + grid.w * 0.75;
            let cy = grid.y + side * 1.5;
            // Wide enough for "+12".
            let w = icon * 1.3;
            let r = Rect::new(cx - w / 2.0, cy - icon / 2.0, w, icon);
            ui.p.rect(r, t.rounding.small, pal.primary.with_alpha(0.18));
            ui.p.text(
                &format!("+{}", items.len() - 3),
                r,
                TextStyle::new(t.font.small * 0.9).weight(700.0).center(),
                pal.primary,
            );
        }
        ui.p.text(
            category.label(),
            Rect::new(
                tile.x + 6.0,
                tile.bottom() - label_h - 4.0 * m.d,
                tile.w - 12.0,
                label_h,
            ),
            TextStyle::new(t.font.small).weight(600.0).center(),
            pal.on_surface,
        );
    }
}

/// One category's apps as a scrolling grid.
fn category_view(ui: &mut Ui, area: Rect, m: &Metrics, launcher: &LauncherState, index: usize) {
    let t = *ui.t;
    let pal = *ui.pal;
    let s = text();
    let Some((category, items)) = launcher.categories.get(index) else {
        return;
    };
    let head = Rect::new(area.x, area.y, area.w, m.title);
    back_title(ui, head, m, category.label(), Some(category.glyph()));
    let count = s.apps_count.replace("{}", &items.len().to_string());
    ui.p.text(
        &count,
        Rect::new(head.right() - 120.0 * m.d, head.y, 120.0 * m.d, head.h),
        TextStyle::new(t.font.small),
        pal.on_surface_variant,
    );
    let grid = Rect::new(area.x, head.bottom(), area.w, area.bottom() - head.bottom());
    ui.scroll(grid, Action::LauncherListScroll(0));
    let cell_w = grid.w / CATEGORY_COLUMNS as f32;
    let rows = ((grid.h / m.cell_h).floor() as usize).max(1);
    let first = launcher.list_first * CATEGORY_COLUMNS;
    for (k, item) in items
        .iter()
        .enumerate()
        .skip(first)
        .take(rows * CATEGORY_COLUMNS)
    {
        let slot = k - first;
        let cell = Rect::new(
            grid.x + (slot % CATEGORY_COLUMNS) as f32 * cell_w,
            grid.y + (slot / CATEGORY_COLUMNS) as f32 * m.cell_h,
            cell_w,
            m.cell_h,
        )
        .inset(2.0 * m.d);
        app_cell(ui, cell, m, item, item_action(item, 0), false);
    }
}

/// Every app A–Z ("Most used" first), in two columns of rows.
fn list_view(ui: &mut Ui, area: Rect, m: &Metrics, launcher: &LauncherState) {
    let t = *ui.t;
    let pal = *ui.pal;
    let s = text();
    let head = Rect::new(area.x, area.y, area.w, m.title);
    back_title(ui, head, m, s.all_apps, None);
    let list = Rect::new(area.x, head.bottom(), area.w, area.bottom() - head.bottom());
    ui.scroll(list, Action::LauncherListScroll(0));
    ui.p.clip(list);
    let col_w = (list.w - m.gap) / 2.0;
    let mut column = 0;
    let mut y = list.y;
    for row in launcher.list.iter().skip(launcher.list_first) {
        let h = match row {
            Row::Header(_) => m.header,
            Row::App(_) => m.row,
        };
        if y + h > list.bottom() + 0.5 {
            if column == 1 {
                break;
            }
            column = 1;
            y = list.y;
        }
        let x = list.x + column as f32 * (col_w + m.gap);
        match row {
            Row::Header(label) => ui.p.text(
                label,
                Rect::new(x + 4.0 * m.d, y, col_w, h),
                TextStyle::new(t.font.smaller).weight(700.0),
                pal.primary,
            ),
            Row::App(item) => app_row(
                ui,
                Rect::new(x, y, col_w, h).inset_xy(0.0, 1.0),
                m,
                item,
                item_action(item, 0),
                false,
            ),
        }
        y += h;
    }
    ui.p.unclip();
}

fn search_field(ui: &mut Ui, search: Rect, launcher: &LauncherState) {
    let t = *ui.t;
    let pal = *ui.pal;
    let a = pal.primary;
    let s = text();
    ui.p.rect(
        search,
        search.h / 2.0,
        pal.surface_container_highest.with_alpha(0.8),
    );
    let icon_x = search.x + t.padding.large + t.icon.small / 2.0;
    let (_, cy) = search.center();
    ui.p.icon(icons::SEARCH, icon_x, cy, t.icon.small, 0.0, a);
    let text_x = icon_x + t.icon.small / 2.0 + t.spacing.medium;
    let text_rect = Rect::new(
        text_x,
        search.y,
        search.right() - t.padding.large - text_x,
        search.h,
    );
    let style = TextStyle::new(t.font.smaller);
    let caret = |x: f32| Rect::new(x, search.y + search.h * 0.28, 1.5, search.h * 0.44);
    if launcher.query.is_empty() {
        ui.p.rect(caret(text_rect.x), 0.75, a);
        ui.p.text(
            s.launcher_placeholder,
            text_rect.offset(t.spacing.small, 0.0),
            style,
            pal.on_surface_variant,
        );
    } else {
        ui.p.text(&launcher.query, text_rect, style, pal.on_surface);
        let (w, _) = ui.p.measure(&launcher.query, style);
        ui.p.rect(
            caret((text_rect.x + w + 1.0).min(text_rect.right())),
            0.75,
            a,
        );
    }
}

/// An app (or result) row: icon and name, highlighted when `selected`.
fn app_row(ui: &mut Ui, r: Rect, m: &Metrics, item: &Item, action: Action, selected: bool) {
    let t = *ui.t;
    let pal = *ui.pal;
    let hovered = ui.hovered(r);
    if selected {
        ui.p.rect(r, t.rounding.small, pal.primary.with_alpha(0.16));
    } else if hovered {
        ui.p.rect(r, t.rounding.small, pal.on_surface.with_alpha(0.07));
    }
    ui.click(r, action);
    let side = 28.0 * m.d;
    let icon = Rect::new(r.x + 8.0 * m.d, r.y + (r.h - side) / 2.0, side, side);
    let mut right = r.right() - 6.0 * m.d;
    if item.tag.is_empty() {
        item_icon(ui, item, icon);
    } else {
        // A command: its glyph on a tinted tile (the error colour for
        // those that end the session), and what to type on the right.
        let ink = if item.group == 5 {
            pal.error
        } else {
            pal.primary
        };
        ui.p.rect(
            icon,
            8.0 * m.d,
            ink.with_alpha(if selected { 0.24 } else { 0.14 }),
        );
        let (cx, cy) = icon.center();
        ui.p.icon(item.glyph, cx, cy, side * 0.62, 1.0, ink);
        let label = format!(">{}", item.tag);
        let style = TextStyle::new(t.font.small * 0.92).weight(600.0).mono();
        let (w, _) = ui.p.measure(&label, style);
        let chip_h = 20.0 * m.d;
        let chip = Rect::new(
            right - w - 14.0 * m.d,
            r.y + (r.h - chip_h) / 2.0,
            w + 14.0 * m.d,
            chip_h,
        );
        ui.p.rect(
            chip,
            chip_h / 2.0,
            pal.on_surface
                .with_alpha(if selected { 0.12 } else { 0.06 }),
        );
        ui.p.text(
            &label,
            chip,
            style.center(),
            if selected {
                pal.on_surface
            } else {
                pal.on_surface_variant
            },
        );
        right = chip.x - 8.0 * m.d;
    }
    let tx = icon.right() + 12.0 * m.d;
    let tw = right - tx;
    let style = TextStyle::new(t.font.smaller).weight(if selected { 600.0 } else { 500.0 });
    if item.subtitle.is_empty() {
        ui.p.text(
            &item.title,
            Rect::new(tx, r.y, tw, r.h),
            style,
            pal.on_surface,
        );
    } else {
        let half = r.h / 2.0;
        ui.p.text(
            &item.title,
            Rect::new(tx, r.y + half * 0.15, tw, half),
            style,
            pal.on_surface,
        );
        ui.p.text(
            &item.subtitle,
            Rect::new(tx, r.y + half * 0.95, tw, half * 0.8),
            TextStyle::new(t.font.small),
            pal.on_surface_variant,
        );
    }
}

/// Something typed: the matches, the selected one highlighted, in two
/// columns.
fn results(ui: &mut Ui, area: Rect, m: &Metrics, launcher: &LauncherState) {
    let t = *ui.t;
    let pal = *ui.pal;
    let s = text();
    if launcher.items.is_empty() {
        ui.p.text(
            s.no_results,
            Rect::new(area.x, area.y, area.w, m.row),
            TextStyle::new(t.font.smaller).center(),
            pal.on_surface_variant,
        );
        return;
    }
    if launcher.is_wallpaper_gallery() {
        wallpaper_results(ui, area, m, launcher);
        return;
    }
    ui.scroll(area, Action::LauncherSelect(usize::MAX));
    let fit = ((area.h / m.row).floor() as usize).max(1);
    for (row, index) in (launcher.first..launcher.items.len()).take(fit).enumerate() {
        let item = &launcher.items[index];
        let r = Rect::new(area.x, area.y + row as f32 * m.row, area.w, m.row).inset_xy(0.0, 1.0);
        // Commands in groups: a thin line where a new group starts.
        if row > 0
            && item.group != 0
            && launcher.items[index - 1].group != 0
            && launcher.items[index - 1].group != item.group
        {
            ui.p.rect(
                Rect::new(r.x + 44.0 * m.d, r.y - 1.0, r.w - 52.0 * m.d, 1.0),
                0.0,
                pal.outline_variant.with_alpha(0.6),
            );
        }
        app_row(
            ui,
            r,
            m,
            item,
            Action::LauncherRun(index),
            index == launcher.selected,
        );
    }
}

/// Wallpaper matches as a horizontal gallery: previews are the main
/// content, with the filename below each one.
fn wallpaper_results(ui: &mut Ui, area: Rect, m: &Metrics, launcher: &LauncherState) {
    let t = *ui.t;
    let pal = *ui.pal;
    ui.scroll(area, Action::LauncherSelect(usize::MAX));
    let gap = 12.0 * m.d;
    let card_w = 132.0 * m.d;
    let card_h = 112.0 * m.d;
    let fit = ((area.w + gap) / (card_w + gap)).floor() as usize;
    let fit = fit.max(1).min(launcher.items.len());
    let total = fit as f32 * card_w + fit.saturating_sub(1) as f32 * gap;
    let start_x = area.x + (area.w - total) / 2.0;
    let start_y = area.y + (area.h - card_h) / 2.0;
    for (column, index) in (launcher.first..launcher.items.len()).take(fit).enumerate() {
        let item = &launcher.items[index];
        let card = Rect::new(
            start_x + column as f32 * (card_w + gap),
            start_y,
            card_w,
            card_h,
        );
        let selected = index == launcher.selected;
        let hovered = ui.hovered(card);
        let style = ui.config.launcher.gallery_style;
        let scale = if selected {
            launcher.gallery_selected_scale(ui.now, style, ui.config.launcher.gallery_animation)
        } else {
            1.0
        };
        let visual_card = Rect::new(
            card.center().0 - card.w * scale / 2.0,
            card.center().1
                - card.h * scale / 2.0
                - launcher.gallery_selected_lift(
                    ui.now,
                    style,
                    ui.config.launcher.gallery_animation,
                ) * m.d,
            card.w * scale,
            card.h * scale,
        );
        if selected && style != GalleryStyle::Minimal {
            ui.p.glow(
                visual_card,
                t.rounding.small,
                pal.primary.with_alpha(match style {
                    GalleryStyle::Cinematic => 0.24,
                    GalleryStyle::Neon => 0.38,
                    GalleryStyle::Minimal => 0.0,
                }),
                match style {
                    GalleryStyle::Cinematic => 7.0 * m.d,
                    GalleryStyle::Neon => 10.0 * m.d,
                    GalleryStyle::Minimal => 0.0,
                },
            );
        }
        ui.p.rect(
            visual_card,
            t.rounding.small,
            if selected {
                pal.primary_container.with_alpha(0.62)
            } else if hovered {
                pal.surface_container_highest.with_alpha(0.72)
            } else {
                pal.surface_container_high.with_alpha(0.48)
            },
        );
        if selected && style == GalleryStyle::Neon {
            ui.p.rect(
                visual_card.inset(1.5 * m.d),
                t.rounding.small,
                pal.primary.with_alpha(0.16),
            );
        }
        ui.click(card, Action::LauncherRun(index));
        let preview_w = visual_card.w - 16.0 * m.d;
        let preview = Rect::new(
            visual_card.x + 8.0 * m.d,
            visual_card.y + 8.0 * m.d,
            preview_w,
            preview_w * 9.0 / 16.0,
        );
        if let Some(image) = &item.preview {
            ui.p.image(
                state::image_key(&format!("wallpaper-preview:{0}", item.subtitle)),
                image,
                preview,
                t.rounding.small,
            );
            if selected && style == GalleryStyle::Cinematic {
                let shine = preview.inset_xy(0.0, preview.h * 0.18);
                ui.p.rect_vgradient(
                    shine,
                    t.rounding.small,
                    pal.primary.with_alpha(0.12),
                    pal.primary.with_alpha(0.0),
                );
            }
        } else {
            let (cx, cy) = preview.center();
            ui.p.icon(
                icons::IMAGE,
                cx,
                cy,
                preview.w * 0.35,
                1.0,
                pal.on_surface_variant,
            );
        }
        ui.p.text(
            &item.title,
            Rect::new(
                visual_card.x + 6.0 * m.d,
                preview.bottom() + 5.0 * m.d,
                visual_card.w - 12.0 * m.d,
                24.0 * m.d,
            ),
            TextStyle::new(t.font.small)
                .center()
                .weight(if selected { 600.0 } else { 500.0 }),
            pal.on_surface,
        );
    }
}

/// How lit the Settings button is now (0–1), breathing every 1.6 s.
fn settings_pulse(now: std::time::Instant) -> f32 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let t = now.duration_since(*START.get_or_init(|| now)).as_secs_f32();
    0.5 - 0.5 * (t * std::f32::consts::TAU / 1.6).cos()
}

/// The account on the left; tools, files, settings and power on the right.
fn strip(ui: &mut Ui, rect: Rect, m: &Metrics) {
    let t = *ui.t;
    let pal = *ui.pal;
    let side = 34.0 * m.d;
    let cy = rect.y + rect.h / 2.0;
    let avatar = Rect::new(rect.x, cy - side / 2.0, side, side);
    if let Some(image) = ui.state.avatar.clone() {
        ui.p.image(state::image_key("avatar"), &image, avatar, side / 2.0);
    } else {
        ui.p.rect(avatar, side / 2.0, pal.primary_container);
        ui.p.icon(
            icons::ACCOUNT_CIRCLE,
            avatar.center().0,
            cy,
            side * 0.8,
            1.0,
            pal.on_primary_container,
        );
    }
    let name = ui.state.user_name.clone();
    let buttons = [
        (icons::SCREENSHOT_REGION, Action::Screenshot),
        (icons::CONTENT_PASTE, Action::ClipboardHistory),
        (icons::MOOD, Action::EmojiPanel),
        (
            icons::FOLDER,
            Action::OpenPath(PathBuf::from("explorer.exe")),
        ),
        (icons::SETTINGS, Action::OpenSettings),
        // Back to Windows as it was (asks first).
        (icons::LOGOUT, Action::ReturnToWindows),
        (icons::POWER_SETTINGS_NEW, Action::ToggleSession),
    ];
    let gap = 4.0 * m.d;
    let total = buttons.len() as f32 * (side + gap) - gap + 10.0 * m.d;
    ui.p.text(
        &name,
        Rect::new(
            avatar.right() + 10.0 * m.d,
            rect.y,
            rect.w - side - 20.0 * m.d - total,
            rect.h,
        ),
        TextStyle::new(t.font.smaller).weight(600.0),
        pal.on_surface,
    );
    let mut x = rect.right() - total;
    for (k, (glyph, action)) in buttons.into_iter().enumerate() {
        // A thin divider between the tools and the system buttons.
        if k == 3 {
            ui.p.rect(
                Rect::new(x + 4.0 * m.d, cy - side * 0.3, 1.0, side * 0.6),
                0.0,
                pal.outline_variant,
            );
            x += 10.0 * m.d;
        }
        let r = Rect::new(x, cy - side / 2.0, side, side);
        let hovered = ui.hovered(r);
        // Settings breathes until it has been opened once: the gear itself
        // fills, takes the accent, turns a little and glows (a halo of the
        // same glyph), with no box behind it.
        let beckon = glyph == icons::SETTINGS && !ui.config.launcher.settings_seen;
        if hovered {
            ui.p.rect(r, t.rounding.small, pal.on_surface.with_alpha(0.08));
        }
        ui.click(r, action);
        let (icx, size) = (r.center().0, side * 0.56);
        if beckon {
            let pulse = settings_pulse(ui.now);
            let ink = pal.on_surface.mix(pal.primary, 0.35 + 0.65 * pulse);
            ui.p.rotated(pulse * 45.0, icx, cy, |p| {
                for (grow, alpha) in [(1.5, 0.12), (1.3, 0.2), (1.14, 0.3)] {
                    p.icon(
                        glyph,
                        icx,
                        cy,
                        size * (1.0 + (grow - 1.0) * pulse),
                        1.0,
                        pal.primary.with_alpha(alpha * pulse),
                    );
                }
                p.icon(glyph, icx, cy, size * (1.0 + 0.08 * pulse), pulse, ink);
            });
        } else {
            ui.p.icon(
                glyph,
                icx,
                cy,
                size,
                0.0,
                if hovered { pal.primary } else { pal.on_surface },
            );
        }
        x += side + gap;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wallpaper_item(path: PathBuf) -> Item {
        Item {
            kind: Kind::Run(Action::SetWallpaper(path)),
            title: "wall".into(),
            subtitle: String::new(),
            glyph: icons::IMAGE,
            preview: None,
            tag: "",
            group: 0,
        }
    }

    #[test]
    fn wallpaper_preview_requests_are_deduplicated() {
        let path = PathBuf::from("wall.jpg");
        let mut launcher = LauncherState::default();
        launcher.items.push(wallpaper_item(path.clone()));

        assert_eq!(launcher.wallpaper_preview_paths(), vec![path.clone()]);
        assert!(launcher.wallpaper_preview_paths().is_empty());

        launcher.wallpaper_preview_failed(path.clone());
        assert_eq!(launcher.wallpaper_preview_paths(), vec![path]);
    }

    #[test]
    fn gallery_navigation_keeps_the_selected_card_visible() {
        let mut launcher = LauncherState {
            items: (0..6)
                .map(|i| wallpaper_item(PathBuf::from(format!("wall-{i}.jpg"))))
                .collect(),
            ..Default::default()
        };

        launcher.move_gallery(4);

        assert_eq!(launcher.selected, 4);
        assert_eq!(launcher.first, 1);
    }

    #[test]
    fn wallpaper_preview_arrival_updates_the_visible_item() {
        let path = PathBuf::from("wall.jpg");
        let mut launcher = LauncherState::default();
        launcher.items.push(wallpaper_item(path.clone()));
        launcher.wallpaper_preview_paths();

        launcher.wallpaper_preview_arrived(
            path,
            norbanner_shell::icons::IconImage {
                width: 1,
                height: 1,
                bgra: vec![0, 0, 0, 255],
            },
        );

        assert!(launcher.items[0].preview.is_some());
    }
    #[test]
    fn opening_again_after_the_wallpaper_command_shows_home() {
        let mut launcher = LauncherState {
            slider: true,
            query: ">wallpaper ".into(),
            ..Default::default()
        };
        launcher.thumbs.insert(PathBuf::from("wall.jpg"), None);

        launcher.clear();
        launcher.refresh(&[], &Config::default());

        assert!(launcher.home);
        assert!(!launcher.slider);
        assert!(launcher.thumbs.is_empty());
    }
}
