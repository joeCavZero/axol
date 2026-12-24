// Starts `axol lsp` for Fire files. The language itself (files, colors) comes
// from the extension fire-lang.fire-highlighting, which knows nothing of Axol.

"use strict";

const { execFile } = require("child_process");
const os = require("os");
const vscode = require("vscode");
const { LanguageClient } = require("vscode-languageclient/node");

// What changes the errors of a file without changing the file.
const WATCHED = ["**/*.fire", "**/axol.toml", "**/axol.lock"];

const PROBE_LIMIT_MS = 10000;

let output;
let watchers = [];

/** The client that is running, if any. */
let client;

/** The last start or stop: they run one at a time. */
let queue = Promise.resolve();

function activate(context) {
    output = vscode.window.createOutputChannel("Axol");
    watchers = WATCHED.map((pattern) => vscode.workspace.createFileSystemWatcher(pattern));

    context.subscriptions.push(
        output,
        ...watchers,

        vscode.commands.registerCommand("axol.restartServer", restart),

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
    const command = vscode.workspace.getConfiguration("axol").get("path").trim() || "axol";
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
