export interface Position {
    line: number;
    character: number;
}

export interface CursorParams {
    textDocument: {
        uri: string;
    };
    position: Position;
}

export interface RemoteCursorParams {
    agent_id: string;
    uri: string;
    position: Position;
}

export interface InvitationGeneratedParams {
    invitation: string;
}

function isRecord(value: unknown): value is Record<string, unknown> {
    return typeof value === "object" && value !== null;
}

function isNonNegativeInteger(value: unknown): value is number {
    return typeof value === "number" && Number.isInteger(value) && value >= 0;
}

export function isPosition(value: unknown): value is Position {
    if (!isRecord(value)) {
        return false;
    }

    return isNonNegativeInteger(value.line) && isNonNegativeInteger(value.character);
}

export function isCursorParams(value: unknown): value is CursorParams {
    if (!isRecord(value) || !isRecord(value.textDocument)) {
        return false;
    }

    return (
        typeof value.textDocument.uri === "string" &&
        value.textDocument.uri.length > 0 &&
        isPosition(value.position)
    );
}

export function isRemoteCursorParams(value: unknown): value is RemoteCursorParams {
    if (!isRecord(value)) {
        return false;
    }

    return (
        typeof value.agent_id === "string" &&
        value.agent_id.length > 0 &&
        typeof value.uri === "string" &&
        value.uri.length > 0 &&
        isPosition(value.position)
    );
}

export function isInvitationGeneratedParams(
    value: unknown,
): value is InvitationGeneratedParams {
    if (!isRecord(value)) {
        return false;
    }

    return typeof value.invitation === "string" && value.invitation.length > 0;
}
