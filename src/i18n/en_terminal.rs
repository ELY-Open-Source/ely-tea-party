pub const MESSAGES: &[(&str, &str)] = &[
    ("et.terminal.restore", "Restore sessions at start"),
    (
        "et.terminal.restore_hint",
        "The next start opens the sessions left: their panes, folders, names, groups and agents' conversations.",
    ),
    ("et.terminal.mascot", "Who peeks"),
    ("et.terminal.shell", "Shell"),
    ("et.terminal.start_in", "Start in"),
    ("et.terminal.start_folder", "Folder"),
    (
        "et.terminal.start_folder_hint",
        "Where sessions start while Start in says Folder",
    ),
    ("et.terminal.scrollback", "Scrollback lines"),
    ("et.terminal.turn_gone", "No longer in scrollback"),
    (
        "et.terminal.turn_unlocated",
        "Not located in scrollback yet",
    ),
    ("et.terminal.option_as_alt", "Option as Alt"),
    ("et.terminal.natural", "Natural text editing"),
    (
        "et.terminal.natural_hint",
        "Option and Command edit by word and line",
    ),
    ("et.terminal.copy_on_select", "Copy on select"),
    ("et.terminal.right_click_paste", "Right click pastes"),
    (
        "et.terminal.right_click_paste_hint",
        "A right press copies the selection, or pastes when nothing is selected.",
    ),
    ("et.terminal.paste_protection", "Ask before a risky paste"),
    (
        "et.terminal.paste_protection_hint",
        "A paste with line breaks that the program would run at once asks first.",
    ),
    (
        "et.terminal.confirm_quit",
        "Ask before closing running sessions",
    ),
    (
        "et.terminal.confirm_quit_hint",
        "Quitting, closing the window or closing the last session asks first while a session runs a program.",
    ),
    ("et.terminal.drag_sessions", "Drag sessions to reorder"),
    (
        "et.terminal.drag_sessions_hint",
        "A drag moves a row to another place in the list",
    ),
    ("et.terminal.session_menu", "Session menu"),
    (
        "et.terminal.session_menu_hint",
        "A right press duplicates the row or closes it",
    ),
    ("et.terminal.files_menu", "Files menu"),
    (
        "et.terminal.files_menu_hint",
        "A right press opens, creates, copies, trashes, or starts a session",
    ),
    (
        "et.terminal.auto_updates",
        "Check for updates automatically",
    ),
    (
        "et.terminal.auto_updates_hint",
        "At start and every 6 hours",
    ),
    ("et.terminal.control", "Command line control"),
    (
        "et.terminal.control_hint",
        "Lets `ely-tea-party ctl` list sessions, read them and type into them, through a local door only your account opens",
    ),
    ("et.explorer.title", "Explorer menu"),
    ("et.explorer.open", "Open in Ely Tea Party"),
    (
        "et.explorer.added",
        "A folder's right-click menu opens it here, on Windows 11 under Show more options, and `ely-tea-party .` in Explorer's address bar.",
    ),
    (
        "et.explorer.absent",
        "Adds Open in Ely Tea Party to a folder's right-click menu, and its folder to your PATH, so `ely-tea-party .` in Explorer's address bar opens there, for you alone.",
    ),
    (
        "et.explorer.other",
        "The menu opens another copy: {command}",
    ),
    ("et.explorer.add", "Add"),
    ("et.explorer.remove", "Remove"),
    ("et.explorer.replace", "Use this copy"),
    ("et.defterm.title", "Default terminal"),
    (
        "et.defterm.ours",
        "Console programs started without a terminal open here.",
    ),
    (
        "et.defterm.elsewhere",
        "Opens console programs started without a terminal, as Run and other apps start them.",
    ),
    ("et.defterm.other", "Another copy opens them: {command}"),
    ("et.defterm.make", "Make default"),
    ("et.defterm.restore", "Restore"),
    ("et.terminal.shortcuts", "Shortcuts"),
];
