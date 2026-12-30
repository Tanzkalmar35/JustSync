import * as vscode from "vscode";
import type { RemoteCursorParams } from "../lsp/messages";

interface RemoteCursor {
    uri: string;
    range: vscode.Range;
}

export class RemoteCursorManager implements vscode.Disposable {
    private readonly decoration = vscode.window.createTextEditorDecorationType({
        backgroundColor: "rgba(49, 116, 143, 0.5)", // Semi-transparent blue
        border: "1px solid #31748f",
        after: {
            contentText: "┃",
            color: "#31748f",
            fontWeight: "bold",
        },
    });

    private readonly cursors = new Map<string, RemoteCursor>();
    private readonly disposables: vscode.Disposable[];

    constructor() {
        this.disposables = [
            vscode.window.onDidChangeVisibleTextEditors(() => this.renderAll()),
            vscode.workspace.onDidCloseTextDocument((document) => {
                const uri = document.uri.toString();
                for (const [agentId, cursor] of this.cursors) {
                    if (cursor.uri === uri) {
                        this.cursors.delete(agentId);
                    }
                }
                this.renderAll();
            }),
        ];
    }

    update(params: RemoteCursorParams): void {
        const position = new vscode.Position(
            params.position.line,
            params.position.character,
        );
        this.cursors.set(params.agent_id, {
            uri: params.uri,
            range: new vscode.Range(position, position),
        });
        this.renderAll();
    }

    clear(): void {
        this.cursors.clear();
        for (const editor of vscode.window.visibleTextEditors) {
            editor.setDecorations(this.decoration, []);
        }
    }

    dispose(): void {
        this.clear();
        for (const disposable of this.disposables) {
            disposable.dispose();
        }
        this.decoration.dispose();
    }

    private renderAll(): void {
        for (const editor of vscode.window.visibleTextEditors) {
            const uri = editor.document.uri.toString();
            const ranges: vscode.Range[] = [];
            for (const cursor of this.cursors.values()) {
                if (cursor.uri === uri) {
                    ranges.push(cursor.range);
                }
            }
            editor.setDecorations(this.decoration, ranges);
        }
    }
}
