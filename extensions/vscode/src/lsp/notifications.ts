import * as vscode from "vscode";
import { LanguageClient } from "vscode-languageclient/node";
import type { InvitationGeneratedParams, RemoteCursorParams } from "./messages";
import {
    InvitationGeneratedNotification,
    RemoteCursorNotification,
    isInvitationGeneratedParams,
    isRemoteCursorParams,
} from "./protocol";

export interface NotificationHandlers {
    onRemoteCursor(params: RemoteCursorParams): void;
    onInvitationGenerated(params: InvitationGeneratedParams): void;
}

export function registerNotifications(
    client: LanguageClient,
    handlers: NotificationHandlers,
): vscode.Disposable {
    const disposables = [
        client.onNotification(RemoteCursorNotification, (params: unknown) => {
            if (!isRemoteCursorParams(params)) {
                console.warn("JustSync: ignoring malformed remoteCursor notification");
                return;
            }
            handlers.onRemoteCursor(params);
        }),
        client.onNotification(InvitationGeneratedNotification, (params: unknown) => {
            if (!isInvitationGeneratedParams(params)) {
                console.warn("JustSync: ignoring malformed invitationGenerated notification");
                return;
            }
            handlers.onInvitationGenerated(params);
        }),
    ];

    return vscode.Disposable.from(...disposables);
}
