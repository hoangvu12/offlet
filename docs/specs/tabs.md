# Tabs: several files in one window

## Goal

One Offlet window holds several open files as tabs, as a browser does. Opening a file from Explorer while Offlet runs adds a tab to the running window and brings it to the front.

## Structure

`App` already holds everything about one document: its page, file, save state, scroll, zoom, selection, find, and the per-format viewers. It stays as it is and becomes **one tab**. A new `Workspace` (`src/tabs.rs`) is the **window part**:

- the list of tabs (`TabList<App>`, a plain model with no UI) and which one is active;
- what every tab shares: the window handle, dialogs, task spawner, recent files and the update notice;
- opening a file, closing a tab, and closing the window.

Each `App` keeps a handle to its `Workspace`, so `app.open(path)` (Ctrl+O, recent files, drag and drop, a Markdown link) goes through the workspace. The workspace switches to a tab that already has the file. It loads into the active tab if that tab is an empty start page, and otherwise into a new tab.

Every tab's view stays mounted, and only the active one is shown. The others are `display: none`, which zgx leaves out of layout, paint and input, so a hidden tab costs nothing per frame. It still keeps everything that lives in the widgets: a text box's caret, scroll and undo, find bars, and the sheet strip's scroll. Unmounting the hidden tabs instead would lose that state. On a switch, focus moves into the new tab's document.

The title bar keeps its 40 px caption, the window drag and the min/max/close buttons. The file title in the middle becomes the tab strip, with a + after the last tab. The empty space after + still drags the window, and a double click there still maximizes it.

## Single instance

zgx-desktop already has this. `Application::application_id` claims a named pipe per session (`\\.\pipe\<id>.<session>`). A later launch writes its file arguments to that pipe as `file:` URLs, calls `AllowSetForegroundWindow` for the running process, and exits. The running process gets `ApplicationEvent::OpenUrls` or `Reopen`. Offlet turns the URLs into paths (`PathCreateFromUrlW`), opens each one in a tab, and brings the window forward (`set_minimized(false)` and `request_focus`). A launch with no file is a `Reopen`, which only brings the window forward.

Restart-to-update starts the new exe while the old one still holds the pipe. The new exe is started with `--after <pid>`, and it waits for that process to exit before it claims the pipe. Without that, the new exe would hand its files to the old one and quit.

## Keys and mouse

Ctrl+T opens a new start tab and Ctrl+W closes the active tab. Ctrl+Tab and Ctrl+Shift+Tab move to the next and previous tab. Ctrl+1 to Ctrl+8 pick a tab, and Ctrl+9 picks the last one. Middle-clicking a tab closes it. Closing a dirty tab asks to save it. Closing the window asks once for each dirty tab, in tab order, and Cancel stops the close. Closing the last tab leaves a start page.

## Risks

- **Memory.** Every open document stays loaded. That is the cost of instant switching.
- **Focus in a hidden tab.** Keys must not reach a hidden view. On a switch, the old tab's view is blurred and the new tab's view is focused.
- **Ctrl+Tab.** zgx uses Ctrl+Tab to move focus out of a text box. The root key handler takes it first and stops that default.
- **AppUserModelID.** Setting an application ID also names Offlet's taskbar group. Existing pinned shortcuts may show as a separate icon once.
- **Startup.** Claiming the pipe adds a little to startup. A second launch waits up to 3 s if the first one is busy.

## Checks

- Unit tests on `TabList`: open, switch, close, reuse of an empty start tab, de-dupe of an open file, and which tabs need a save prompt when the window closes. Also a unit test that turns a `file:` URL into a path.
- A throwaway GitHub Actions run on Windows. It opens three generated files, switches tabs, types, closes a tab, and opens a fourth with a second `offlet.exe <file>` launch, with screenshots. It also measures frame time (`ZGX_PROFILE=1`) while typing and scrolling in the 34-page document, before and after this change.

## Follow-ups

- Drag tabs to reorder them.
- Drag a tab out into its own window.
- Reopen the last session's tabs at launch.
