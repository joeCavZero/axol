// Starts `axol lsp` for Fire files, and runs `axol run` and `axol test` for the
// buttons that it puts over the code. The language itself (files, colors) comes
// from the extension fire-lang.fire-highlighting, which knows nothing of Axol.

"use strict";

const { execFile } = require("child_process");
const fs = require("fs");
const os = require("os");
const path = require("path");
const vscode = require("vscode");
const { LanguageClient } = require("vscode-languageclient/node");

// What changes the errors of a file without changing the file.
const WATCHED = ["**/*.fire", "**/*.axol", "**/axol.toml", "**/axol.lock"];

const PROBE_LIMIT_MS = 10000;

let output;
let watchers = [];

/** The client that is running, if any. */
let client;

/** The last start or stop: they run one at a time. */
let queue = Promise.resolve();

/** What a button started, while it runs. */
let running;

/** The last button that was pressed: they are answered one at a time. */
let pressed = Promise.resolve();

function activate(context) {
    output = vscode.window.createOutputChannel("Axol");
    watchers = WATCHED.map((pattern) => vscode.workspace.createFileSystemWatcher(pattern));

    context.subscriptions.push(
        output,
        ...watchers,

        vscode.commands.registerCommand("axol.restartServer", restart),

        // Not in package.json, for they need what the server gives with a button.
        vscode.commands.registerCommand("axol.run", (folder, file) =>
            press(folder, file ? ["run", file] : ["run"]),
        ),

        vscode.commands.registerCommand("axol.test", (folder, name) =>
            press(folder, ["test", "--exact", name]),
        ),

        vscode.tasks.onDidEndTask((event) => {
            if (event.execution === running) {
                running = undefined;
            }
        }),

        // Now there can be buttons.
        vscode.workspace.onDidGrantWorkspaceTrust(restart),

        vscode.workspace.onDidChangeConfiguration((event) => {
            if (event.affectsConfiguration("axol.path")) {
                restart();
            }
        }),
    );

    // Not awaited: a server that does not start is not an extension that
    // does not activate.
    restart();
}

function deactivate() {
    return enqueue(stop);
}

function restart() {
    return enqueue(async () => {
        await stop();
        await start();
    });
}

function enqueue(work) {
    queue = queue.then(work).catch((error) => output.appendLine(String(error)));

    return queue;
}

async function start() {
    const command = axolPath();
    const problem = await findProblem(command);

    if (problem) {
        showProblem(problem);
        return;
    }

    const server = {
        command,
        args: ["lsp"],
        options: { cwd: workingFolder() },
    };

    client = new LanguageClient("axol", "Axol", server, {
        documentSelector: [
            { scheme: "file", language: "fire" },
            { scheme: "untitled", language: "fire" },
        ],
        synchronize: { fileEvents: watchers },
        outputChannel: output,

        // The server only gives the buttons to who has their commands.
        initializationOptions: { runButtons: vscode.workspace.isTrusted },
    });

    // If it fails here, the client itself tells the user.
    await client.start();
}

async function stop() {
    const stopping = client;

    client = undefined;

    // One that failed to start, or crashed too often, can't be stopped.
    if (!stopping?.needsStop()) {
        return;
    }

    try {
        await stopping.stop();
    } catch (error) {
        // It did not answer in time and was killed: another can start.
        output.appendLine(`The server did not stop well: ${error}`);
    }
}

function axolPath() {
    return vscode.workspace.getConfiguration("axol").get("path").trim() || "axol";
}

/** Runs what a button is for, once the one pressed before it was started. */
function press(folder, args) {
    pressed = pressed.then(() => run(folder, args)).catch((error) => {
        output.appendLine(String(error));
        vscode.window.showErrorMessage(`Axol could not be run: ${error.message ?? error}`);
    });

    return pressed;
}

/**
 * Runs Axol in `folder`, always in the same terminal: what is still running there
 * is stopped. There is no shell: each argument gets to the program as it is,
 * whatever the names of the files are.
 */
async function run(folder, args) {
    if (!vscode.workspace.isTrusted) {
        askForTrust();
        return;
    }

    if (![folder, ...args].every((text) => typeof text === "string" && text)) {
        throw new Error("the buttons over the code are the ones that know what to run");
    }

    const command = axolPath();
    const program = findProgram(command);

    if (!program) {
        showProblem(`Axol was not found: there is no program '${command}'.`);
        return;
    }

    // Tasks put values in the place of these, and some of them run commands.
    const name = [program, folder, ...args].find((text) => text.includes("${"));

    if (name) {
        throw new Error(`VS Code can't use a name with '\${' in it: '${name}'. Use a terminal.`);
    }

    // The program is read from the disk. If one can't be saved, VS Code says why.
    if (!(await vscode.workspace.saveAll())) {
        return;
    }

    await stopRunning();

    const task = new vscode.Task(
        { type: "axol" },
        vscode.TaskScope.Workspace,
        "axol",
        "axol",
        new vscode.ProcessExecution(program, args, { cwd: folder }),
        [],
    );

    task.presentationOptions = {
        reveal: vscode.TaskRevealKind.Always,
        panel: vscode.TaskPanelKind.Dedicated,
        clear: true,
        showReuseMessage: false,
    };

    running = await vscode.tasks.executeTask(task);
}

async function stopRunning() {
    const stopping = running;

    if (!stopping) {
        return;
    }

    await new Promise((resolve) => {
        const ended = vscode.tasks.onDidEndTask((event) => {
            if (event.execution === stopping) {
                ended.dispose();
                resolve();
            }
        });

        stopping.terminate();
    });
}

async function askForTrust() {
    const manage = "Manage Workspace Trust";

    const chosen = await vscode.window.showWarningMessage(
        "This folder is in Restricted Mode: Axol does not run what is in it.",
        manage,
    );

    if (chosen === manage) {
        await vscode.commands.executeCommand("workbench.trust.manage");
    }
}

/**
 * The full path of the program `command`, or undefined. A name alone is looked for
 * only in the PATH: Windows would start in the folder where the program runs, which
 * is the project's.
 */
function findProgram(command) {
    const names =
        process.platform === "win32" && !/\.exe$/i.test(command) ? [`${command}.exe`] : [command];

    // With a folder in it, it starts where the server does.
    const folders = /[\\/]/.test(command)
        ? [workingFolder()]
        : (process.env.PATH ?? "").split(path.delimiter).filter((folder) => path.isAbsolute(folder));

    return folders
        .flatMap((folder) => names.map((name) => path.resolve(folder, name)))
        .find(isProgram);
}

function isProgram(file) {
    try {
        fs.accessSync(file, fs.constants.X_OK);

        return fs.statSync(file).isFile();
    } catch {
        return false;
    }
}

/**
 * Never the project's folder, which is the client's default: Windows looks
 * for programs in the current folder first, so a project could bring its own
 * axol.exe.
 */
function workingFolder() {
    return os.homedir();
}

/**
 * Why `command` can't be the server, or undefined if it can. An Axol without
 * `lsp` would answer with its help, which the client can't read, so its help
 * is what is asked for here.
 */
function findProblem(command) {
    return new Promise((resolve) => {
        const options = { cwd: workingFolder(), timeout: PROBE_LIMIT_MS, windowsHide: true };

        execFile(command, ["help"], options, (error, stdout) => {
            if (error?.code === "ENOENT") {
                resolve(`Axol was not found: there is no program '${command}'.`);
            } else if (error) {
                resolve(`Axol could not be run ('${command}'): ${error.message.trim()}`);
            } else if (!/^\s*lsp\s/m.test(stdout)) {
                resolve(`'${command}' has no language server: it is an older Axol, or another program.`);
            } else {
                resolve(undefined);
            }
        });
    });
}

/** Not awaited by who calls it: the message may stay open for long. */
async function showProblem(problem) {
    const openSettings = "Open Settings";

    output.appendLine(problem);

    const chosen = await vscode.window.showErrorMessage(
        `${problem} Fire files are not checked. Set 'axol.path' to an Axol with 'axol lsp'.`,
        openSettings,
    );

    if (chosen === openSettings) {
        await vscode.commands.executeCommand("workbench.action.openSettings", "axol.path");
    }
}

module.exports = { activate, deactivate };
