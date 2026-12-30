import * as vscode from "vscode";
import {
    CloseAction,
    ErrorAction,
    LanguageClient,
    LanguageClientOptions,
    ServerOptions,
    TransportKind,
} from "vscode-languageclient/node";
import { RemoteCursorManager } from "./features/cursors";
import { registerNotifications } from "./lsp/notifications";
import { CursorNotification } from "./lsp/protocol";

let client: LanguageClient | undefined;
let statusBarItem: vscode.StatusBarItem;
let sessionDisposables: vscode.Disposable[] = [];

const SERVER_PATH = "just_sync_client";

export function activate(context: vscode.ExtensionContext) {
    console.log(">> JustSync Extension Active");

    // create status bar Button
    statusBarItem = vscode.window.createStatusBarItem(
        vscode.StatusBarAlignment.Left,
        100,
    );
    statusBarItem.command = "justsync.toggle";
    context.subscriptions.push(statusBarItem);

    // register toggle command
    const commandId = "justsync.toggle";
    context.subscriptions.push(
        vscode.commands.registerCommand(commandId, async () => {
            if (client && client.isRunning()) {
                await stopClient();
            } else {
                await showStartMenu();
            }
        }),
    );

    updateStatusBar(false);
    statusBarItem.show();
}

export function deactivate(): Thenable<void> | undefined {
    return stopClient();
}

// --- Helper Functions ---

async function showStartMenu() {
    const selection = await vscode.window.showQuickPick(
        ["Host", "Join"],
        { placeHolder: "Start JustSync..." },
    );

    if (!selection) return;

    let args: string[] = [];
    let modeLabel = "";

    if (selection.startsWith("Host")) {
        args = ["--mode", "host"];
        modeLabel = "Host";
    } else {
        args = ["--mode", "peer"];
        modeLabel = "Peer";

        const invite = await vscode.window.showInputBox({ title: "Session invitation" })
        if (!invite) return;

        args.push("--invitation");
        args.push(invite);
    }

    await startClient(args, modeLabel);
}

async function startClient(args: string[], modeLabel: string) {
    const serverOptions: ServerOptions = {
        run: { command: SERVER_PATH, args: args, transport: TransportKind.stdio },
        debug: { command: SERVER_PATH, args: args, transport: TransportKind.stdio },
    };

    const clientOptions: LanguageClientOptions = {
        documentSelector: [{ scheme: "file", language: "*" }],
        errorHandler: {
            error: () => ({ action: ErrorAction.Shutdown }),
            closed: () => ({ action: CloseAction.DoNotRestart }),
        },
    };

    const newClient = new LanguageClient(
        "justsync",
        "JustSync Client",
        serverOptions,
        clientOptions,
    );
    client = newClient;

    // set up notification handlers
    const cursors = new RemoteCursorManager();
    const notifications = registerNotifications(newClient, {
        onRemoteCursor: (params) => cursors.update(params),
        onInvitationGenerated: (params) => {
            void showInvitation(params.invitation);
        },
    });
    const disposables: vscode.Disposable[] = [cursors, notifications];

    try {
        await newClient.start();

        // Start tracking local cursor
        disposables.push(setupLocalCursorTracking(newClient));
        sessionDisposables = disposables;

        updateStatusBar(true, modeLabel);
        vscode.window.showInformationMessage(`JustSync Started (${modeLabel})`);
    } catch (e) {
        for (const disposable of disposables) {
            disposable.dispose();
        }
        try {
            await newClient.stop();
        } catch {
            // Ignore cleanup errors after a failed start.
        }
        client = undefined;
        vscode.window.showErrorMessage(`Failed to start JustSync: ${e}`);
        updateStatusBar(false);
    }
}

async function showInvitation(invitation: string): Promise<void> {
    const copyAction = "Copy Invitation";
    const selection = await vscode.window.showInformationMessage(
        `JustSync session invitation: ${invitation}`,
        copyAction,
    );
    if (selection === copyAction) {
        await vscode.env.clipboard.writeText(invitation);
    }
}

function setupLocalCursorTracking(languageClient: LanguageClient): vscode.Disposable {
    return vscode.window.onDidChangeTextEditorSelection((e) => {
        if (!languageClient.isRunning()) {
            return;
        }

        const selection = e.selections[0];
        if (!selection) {
            return;
        }

        const position = selection.active;
        void languageClient
            .sendNotification(CursorNotification, {
                textDocument: { uri: e.textEditor.document.uri.toString() },
                position: {
                    line: position.line,
                    character: position.character,
                },
            })
            .catch((error) => {
                console.warn("JustSync: failed to send cursor notification", error);
            });
    });
}

async function stopClient() {
    for (const disposable of sessionDisposables) {
        disposable.dispose();
    }
    sessionDisposables = [];

    const activeClient = client;
    client = undefined;

    if (!activeClient) {
        updateStatusBar(false);
        return;
    }

    try {
        await activeClient.stop();
    } catch {
        // Ignore stop errors
    } finally {
        updateStatusBar(false);
        vscode.window.showInformationMessage("JustSync Stopped");
    }
}

function updateStatusBar(running: boolean, info?: string) {
    if (running) {
        statusBarItem.text = `$(radio-tower) JustSync: ${info}`;
        statusBarItem.tooltip = "Click to Stop JustSync";
        statusBarItem.backgroundColor = new vscode.ThemeColor(
            "statusBarItem.warningBackground",
        );
    } else {
        statusBarItem.text = `$(play) JustSync`;
        statusBarItem.tooltip = "Click to Start Host/Join";
        statusBarItem.backgroundColor = undefined;
    }
}
