import type { TaskObjectiveSourceDto } from "../../app/tauri/types";

export type TaskSourceReference = { kind: "INSPECT" | "TALK"; targetKey: string; sourceNodeId: number };
export type TaskSourceRequest = TaskSourceReference & {
  worldbookId: number; branchId: number; taskKey: string; objectiveId: string;
};
export type TaskSourceState = { status: "closed" }
  | { status: "loading"; request: TaskSourceRequest }
  | { status: "ready"; request: TaskSourceRequest; source: TaskObjectiveSourceDto }
  | { status: "error"; request: TaskSourceRequest; message: string };

export function taskSourceMatchesRequest(value: TaskObjectiveSourceDto, request: TaskSourceRequest): boolean {
  return ["worldbookId", "branchId", "taskKey", "objectiveId", "kind", "targetKey", "sourceNodeId"]
    .every((key) => value[key as keyof TaskObjectiveSourceDto] === request[key as keyof TaskSourceRequest]);
}

/** Read-only requests. Closing, leaving or replacing a view invalidates both
 * success and failure callbacks, even when the same objective is opened again. */
export function createTaskSourceReader(read: (request: TaskSourceRequest) => Promise<TaskObjectiveSourceDto>,
  onState: (state: TaskSourceState) => void) {
  let epoch = 0;
  return {
    cancel() { epoch += 1; },
    close() { epoch += 1; onState({ status: "closed" }); },
    async open(request: TaskSourceRequest) {
      const current = ++epoch;
      const captured = { ...request };
      onState({ status: "loading", request: captured });
      try {
        const source = await read(captured);
        if (current !== epoch) return;
        if (!taskSourceMatchesRequest(source, captured)) throw new Error("来源与当前时间线或目标不一致，请返回任务后重新打开。");
        onState({ status: "ready", request: captured, source });
      } catch (failure) {
        if (current !== epoch) return;
        onState({ status: "error", request: captured,
          message: failure instanceof Error ? failure.message : String(failure) });
      }
    },
  };
}
