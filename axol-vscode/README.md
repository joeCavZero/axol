# Axol for VS Code

For `.fire` files, while you type and before you save:

- the errors and warnings of `axol check`, and fixes for some of them (`Ctrl+.`);
- what a name is and its documentation, with the mouse over it;
- `Go to Definition`, and the Outline of the file;
- what can be written next: names, reserved words, what a module shows, the fields
  and methods of a value, types, and the paths of `import("`;
- the parameters of the call you are writing;
- `Find All References`, and renaming with `F2` in the whole project. If it is not sure
  about some of the uses, a preview shows them apart;
- the imports of the project, corrected when you rename a file or folder in the
  Explorer;
- `▶ Run` over `func main`, and `▶ Test` over each test.

Your program only runs when you press one of these buttons. They save all the files,
and always use the same terminal: what is still running there is stopped. What it sees and what it does not is in
`docs/editor.md`, in the Axol repository.

After `x.`, if nothing says what the type of `x` is, the list has the methods of
**all** the values of the std, with their types at the side, and the members of the
types of this file: `x` may not have them. A type hint (`x: string`) leaves only
the right ones.

In `.fire` files, this extension turns off `editor.wordBasedSuggestions`, with which
VS Code would offer any word of the file where there is nothing to offer. Your own
settings for `[fire]` win.

The colors come from another extension, `fire-lang.fire-highlighting`, which this
one needs.

## Install

1. [Install `axol`](https://github.com/joeCavZero/axol#install).

2. Download
   [`fire-highlighting.vsix`](https://github.com/joeCavZero/axol/releases/latest/download/fire-highlighting.vsix)
   and [`axol-vscode.vsix`](https://github.com/joeCavZero/axol/releases/latest/download/axol-vscode.vsix).

3. Install them in this order, since the second one needs the first:

   ```sh
   code --install-extension fire-highlighting.vsix
   code --install-extension axol-vscode.vsix
   ```

4. If VS Code was open, run `Developer: Reload Window` from the Command Palette.

With `axol` in the `PATH`, there is no need to set `axol.path`.

### Building from the code

To work on the code, you need Rust, Node.js with npm, and the `fire` and `axol`
repositories. Here, `<fire>` and `<axol>` are the folders where you have them.

1. Build Axol. The program is `<axol>/target/release/axol` (`axol.exe` on
   Windows).

   ```sh
   cd <axol>
   cargo build --release
   ```

2. Build and install the colors. They come **first**: they are not in the
   Marketplace, and without them this extension does not start.

   ```sh
   cd <fire>/fire-highlighting
   npx @vscode/vsce package --allow-missing-repository --skip-license
   code --install-extension fire-highlighting-0.2.0.vsix
   ```

3. Build and install this extension. `npm install` is not optional: what it
   downloads goes inside the package.

   ```sh
   cd <axol>/axol-vscode
   npm install
   npx @vscode/vsce package --allow-missing-repository --skip-license
   code --install-extension axol-vscode-0.2.0.vsix
   ```

4. If VS Code was open, run `Developer: Reload Window` from the Command Palette.

5. Set `axol.path`, in your **user** settings, to the full path of the program of
   step 1:

   ```json
   "axol.path": "/home/me/axol/target/release/axol"
   ```

   On Windows, `"C:\\Users\\me\\axol\\target\\release\\axol.exe"`. This step is not
   needed if the `axol` in your `PATH` is a recent one: `axol help` must list `lsp`.

## Settings and commands

| Name                            | What it does                                                    |
|---------------------------------|-----------------------------------------------------------------|
| `axol.path`                     | the program to run: a name in the `PATH` (by default, `axol`) or a full path. Changing it restarts the server |
| `Axol: Restart Language Server` | starts the server again, from the Command Palette               |

In a folder that you do not trust (*Restricted Mode*) there are no buttons to run and
test, since they run what is in the folder. The rest works.

A project can't set `axol.path`: opening a folder must not choose which program
runs. In a `.vscode/settings.json` it is ignored.

## After building Axol again

Run `Axol: Restart Language Server`: until then, the old server goes on.

On Windows, the server that is open keeps `cargo build` from replacing
`axol.exe`. Close VS Code before building, or copy `axol.exe` to another folder,
set `axol.path` to the copy, and copy it again after each build, with VS Code
closed.

## No errors show up

- A message says that Axol was not found or has no language server: its button
  opens `axol.path`. The colors work all the same.
- See the `Axol` channel of the Output panel.
- Files inside `.axol/` are libraries that were downloaded: they are not checked.

If there are errors but nothing shows up with the mouse over a name, or there is no
`▶ Run` over the `func main` of the entry file, in a trusted folder, the server is an
old one: install the latest Axol, or build it again, and restart the server.
