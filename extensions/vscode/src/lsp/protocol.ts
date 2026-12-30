import { ProtocolNotificationType } from "vscode-languageclient/node";
import type {
    CursorParams,
    InvitationGeneratedParams,
    RemoteCursorParams,
} from "./messages";

export const CursorNotification = new ProtocolNotificationType<CursorParams, void>(
    "$/justsync/cursor",
);

export const RemoteCursorNotification = new ProtocolNotificationType<
    RemoteCursorParams,
    void
>("$/justsync/remoteCursor");

export const InvitationGeneratedNotification = new ProtocolNotificationType<
    InvitationGeneratedParams,
    void
>("$/justsync/invitationGenerated");

export {
    isCursorParams,
    isInvitationGeneratedParams,
    isPosition,
    isRemoteCursorParams,
} from "./messages";
export type {
    CursorParams,
    InvitationGeneratedParams,
    Position,
    RemoteCursorParams,
} from "./messages";
