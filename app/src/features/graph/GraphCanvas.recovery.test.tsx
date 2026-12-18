// @vitest-environment jsdom
import type { Graph, GraphConfig } from "@cosmos.gl/graph";
import type { Device, luma } from "@luma.gl/core";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { GraphCanvas } from "./GraphCanvas";
import { toGraphology } from "./toGraphology";
import { useFold } from "./useFold";

afterEach(cleanup);

const graph = toGraphology({
  nodes: [
    {
      id: "root",
      name: "root",
      kind: "file",
      has_children: true,
      enriched: false,
    },
    {
      id: "child",
      name: "child",
      kind: "item",
      has_children: false,
      enriched: false,
    },
    {
      id: "peer",
      name: "peer",
      kind: "item",
      has_children: false,
      enriched: false,
    },
  ],
  edges: [
    { from: "root", to: "child", edge_family: "contains", relation_kind: null },
    {
      from: "child",
      to: "peer",
      edge_family: "depends_on",
      relation_kind: "calls",
    },
  ],
  node_total: 3,
  edge_total: 2,
  truncated: false,
  concept_groups: [],
  excluded: {
    nodes: 0,
    nodes_by_kind: {},
    edges_dangling_filtered: 0,
    edges_dangling_unresolved: 0,
    edges_left_out: 0,
  },
});

class Gpu {
  constructor(
    readonly canvas: HTMLCanvasElement,
    readonly autoResize: boolean | undefined,
    readonly debugShaders: string | undefined,
  ) {}
  lost = false;
  contextAvailable = true;
  reentrantStop = false;
  stopping = false;
  invalidProjection = false;
  readAfterLoss = false;
  released = false;
  rendererReleased = false;
  error!: () => unknown;
  settle!: () => void;
  moving = false;
  linksVisible = true;
  visiblePoints = 0;
  coloredLinks = 0;
  destroy() {
    this.released = true;
  }
}

it("requests resizing and disables the shader debugger on both devices", () => {
  const map = drawing();
  const first = map.devices[0];
  fireEvent(first.canvas, new Event("webglcontextlost"));
  for (const device of [first, map.devices[1]]) {
    expect(device.autoResize).toBe(true);
    expect(device.debugShaders).toBe("never");
  }
});

it("distinguishes an early loss from a link failure before the browser event", async () => {
  const map = drawing();
  const first = map.devices[0];
  first.lost = true;
  act(() => {
    expect(first.error()).toBe(true);
    first.canvas.dispatchEvent(new Event("webglcontextlost"));
  });
  const next = map.devices[1];
  expect(next.canvas.isConnected).toBe(true);
  fireEvent(next.canvas, new Event("webglcontextlost"));
  fireEvent.click(screen.getByRole("button", { name: "Retry" }));
  const retry = map.devices[2];
  act(() => {
    expect(retry.error()).toBe(true);
  });
  expect(screen.getByRole("alert").textContent).toContain(
    "Could not draw the graph",
  );
  await waitFor(() => expect(retry.released).toBe(true));
  expect(map.ready()).toBe(false);
});

it.each([
  "construction",
  "initialization",
] as const)("releases the device when %s fails", async (failure) => {
  const map = drawing(failure);
  await screen.findByRole("alert");
  expect(map.ready()).toBe(false);
  const device = map.devices[0];
  await waitFor(() => expect(device.released).toBe(true));
  expect(device.canvas.parentNode).toBeNull();
  if (failure === "initialization") expect(device.rendererReleased).toBe(true);
});

it("offers manual Retry when WebGL cannot supply a context", () => {
  const map = drawing();
  const first = map.devices[0];
  first.contextAvailable = false;
  act(() => {
    expect(first.error()).toBe(true);
  });
  expect(screen.getByRole("button", { name: "Retry" })).toBeDefined();
});

it("does not fit an invalid projection when the device fails during upload", async () => {
  const map = drawing("upload");
  await screen.findByRole("alert");
  expect(map.devices[0].readAfterLoss).toBe(false);
});

it("ignores a simulation ending synchronously on a failed device", async () => {
  const map = drawing();
  const device = map.devices[0];
  await waitFor(() => expect(device.moving).toBe(true));
  act(() => {
    device.error();
    device.settle();
  });
  expect(device.readAfterLoss).toBe(false);
  expect(map.ready()).toBe(false);
});

it("does not stop a renderer again inside its own end notification", async () => {
  const map = drawing();
  const device = map.devices[0];
  await waitFor(() => expect(device.moving).toBe(true));
  act(() => device.settle());
  expect(device.reentrantStop).toBe(false);
  expect(map.ready()).toBe(true);
});

it("reports the seed draw before settling and starts fresh after loss", async () => {
  vi.useFakeTimers();
  const advance = (ms: number) =>
    act(async () => {
      await vi.advanceTimersByTimeAsync(ms);
    });
  await advance(16);
  try {
    const map = drawing(undefined, true);
    fireEvent.click(screen.getByRole("button", { name: "Show load times" }));
    expect(screen.getByText("Body: reused")).toBeTruthy();
    await advance(0);
    expect(screen.queryByText(/^Layout setup/)).toBeNull();
    expect(screen.queryByText(/^Original preparation/)).toBeNull();
    expect(screen.queryByText(/^First draw:/)).toBeNull();
    await advance(16);
    expect(map.devices[0].moving).toBe(false);
    expect(screen.getByText("First draw: 22 ms")).toBeTruthy();
    await advance(16);
    expect(map.devices[0].moving).toBe(true);
    expect(
      screen.getByText(
        "Layout setup paused the page for 0 ms. You can filter while points move.",
      ),
    ).toBeTruthy();
    expect(screen.getByText("Projected: 6 ms")).toBeTruthy();

    expect(screen.queryByText(/^Settled:/)).toBeNull();
    act(() => map.devices[0].settle());
    expect(screen.getByText("Settled: 38 ms")).toBeTruthy();
    fireEvent(map.devices[0].canvas, new Event("webglcontextlost"));
    fireEvent.click(screen.getByRole("button", { name: "Show load times" }));
    expect(screen.queryByText(/^Settled:/)).toBeNull();
  } finally {
    vi.useRealTimers();
  }
});

function drawing(
  failure?: "construction" | "initialization" | "upload",
  timed = false,
) {
  const timing = timed
    ? { asked: 10, header: 11, body: 11, cached: true }
    : undefined;
  const devices: Gpu[] = [];
  let ready = false;
  const gpu = {
    createDevice(
      options: NonNullable<Parameters<typeof luma.createDevice>[0]>,
    ) {
      if (options.type !== "webgl" || !options.adapters?.length)
        throw new Error("no WebGL adapter available");
      const context = options.createCanvasContext;
      if (
        !context ||
        context === true ||
        !(context.canvas instanceof HTMLCanvasElement)
      )
        throw Error("missing canvas");
      const device = new Gpu(
        context.canvas,
        context.autoResize,
        options.debugShaders,
      );
      devices.push(device);
      Object.defineProperty(device.canvas, "getContext", {
        value: (name: string) =>
          name === "webgl2" && device.contextAvailable
            ? { isContextLost: () => device.lost }
            : null,
      });
      device.error = () => {
        device.invalidProjection = true;
        return options.onError?.(new Error("link failed"));
      };
      return Promise.resolve(device as unknown as Device);
    },
    createGraph(
      host: HTMLDivElement,
      config: GraphConfig,
      pending: Promise<Device>,
    ) {
      const device = devices[devices.length - 1];
      device.settle = () => config.onSimulationEnd?.();
      host.append(device.canvas);
      if (failure === "construction") throw new Error("no renderer");
      return {
        ready:
          failure === "initialization"
            ? Promise.reject(new Error("initialization failed"))
            : pending,
        isReady: true,
        setConfigPartial(change: Partial<GraphConfig>) {
          if (change.renderLinks !== undefined)
            device.linksVisible = change.renderLinks;
        },
        setPointPositions() {},
        setPointColors() {},
        setPointSizes(sizes: Float32Array) {
          device.visiblePoints = sizes.filter((size) => size > 0).length;
        },
        setLinks() {},
        setLinkColors(colors: Float32Array) {
          device.coloredLinks = colors.filter(
            (alpha, i) => i % 4 === 3 && alpha > 0,
          ).length;
        },
        setLinkWidths() {},
        render() {
          if (failure === "upload") device.error();
        },
        fitViewByPointPositions() {},
        getZoomLevel: () => 1,
        getPointPositions() {
          if (device.invalidProjection) device.readAfterLoss = true;
          return [0, 0, 10, 10, 20, 20];
        },
        spaceToScreenPosition(p: number[]) {
          if (device.invalidProjection) device.readAfterLoss = true;
          return p;
        },
        spaceToScreenRadius: (r: number) => r,
        getPointRadiusByIndex: () => 1,
        unpause() {},
        start() {
          device.moving = true;
        },
        stop() {
          if (device.stopping) device.reentrantStop = true;
          if (device.moving) {
            device.moving = false;
            device.stopping = true;
            device.settle();
            device.stopping = false;
          }
        },
        destroy() {
          device.rendererReleased = true;
        },
      } as unknown as Graph;
    },
  };
  const unavailable = () => {
    ready = false;
  };
  const onReady = () => {
    ready = true;
  };
  function MapView({
    notify,
    kind,
  }: {
    notify?: () => void;
    kind?: string | null;
  }) {
    return (
      <GraphCanvas
        gpu={gpu}
        timing={timing}
        kind={kind}
        graph={graph}
        fold={useFold(graph)}
        selectedFold={{ canFold: false, isFolded: false, toggle() {} }}
        onReady={onReady}
        onUnavailable={notify}
      />
    );
  }
  const view = render(<MapView notify={unavailable} />);
  return {
    ...view,
    devices,
    ready: () => ready,
    filter: (kind: string | null) =>
      view.rerender(<MapView notify={unavailable} kind={kind} />),
    subscribe: (notify?: () => void) =>
      view.rerender(<MapView notify={notify} />),
  };
}

it("shows points before restoring links and cancels a superseded restore", async () => {
  const map = drawing();
  const device = map.devices[0];
  await waitFor(() => expect(device.moving).toBe(true));
  act(() => device.settle());
  map.filter("file");
  expect(device.visiblePoints).toBe(1);
  expect(device.linksVisible).toBe(false);
  map.filter(null);
  expect(device.visiblePoints).toBe(3);
  expect(device.linksVisible).toBe(false);
  map.filter("file");
  await new Promise(requestAnimationFrame);
  expect(device.linksVisible).toBe(false);
  map.filter("item");
  expect(device.visiblePoints).toBe(2);
  expect(device.linksVisible).toBe(true);
  expect(device.coloredLinks).toBe(1);
  map.filter(null);
  await waitFor(() => expect(device.linksVisible).toBe(true));
  expect(device.coloredLinks).toBe(2);
  expect(device.canvas.isConnected).toBe(true);
});

it("keeps a link-free kind selected when the drawing recovers", async () => {
  const map = drawing();
  map.filter("file");
  fireEvent(map.devices[0].canvas, new Event("webglcontextlost"));
  const replacement = map.devices[1];
  await waitFor(() => expect(replacement.moving).toBe(true));
  expect(replacement.visiblePoints).toBe(1);
  expect(replacement.linksVisible).toBe(false);
});

it("notifies only the current consumer and supports a standalone drawing", () => {
  const map = drawing();
  let unavailable = false;
  map.subscribe(() => {
    unavailable = true;
  });
  const canvas = () => {
    const current = map.container.querySelector("canvas");
    if (!current) throw new Error("no drawing after subscription change");
    return current;
  };
  fireEvent(canvas(), new Event("webglcontextlost"));
  expect(unavailable).toBe(true);
  map.subscribe();
  fireEvent(canvas(), new Event("webglcontextlost"));
  expect(screen.getByRole("button", { name: "Retry" })).toBeDefined();
});

it("replaces a lost canvas once, ignores stale errors and releases each drawing", async () => {
  const map = drawing();
  const first = map.devices[0];
  await waitFor(() => expect(first.moving).toBe(true));
  act(() => first.settle());
  expect(map.ready()).toBe(true);
  fireEvent(first.canvas, new Event("webglcontextlost"));
  expect(map.ready()).toBe(false);
  const second = map.devices[1];
  expect(second.canvas).not.toBe(first.canvas);
  expect(second.canvas.isConnected).toBe(true);
  expect(first.canvas.parentNode).toBeNull();
  await waitFor(() =>
    expect(first.released && first.rendererReleased).toBe(true),
  );
  act(() => {
    first.error();
    first.settle();
  });
  expect(second.canvas.isConnected).toBe(true);
  await waitFor(() => expect(second.moving).toBe(true));
  act(() => second.settle());
  expect(map.ready()).toBe(true);
  second.lost = true;
  act(() => {
    expect(second.error()).toBe(true);
  });
  expect(map.ready()).toBe(false);
  expect(screen.getByRole("alert").textContent).toContain(
    "Could not draw the graph",
  );
  expect(map.container.querySelector("canvas")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Retry" }));
  const third = map.devices[2];
  await waitFor(() => expect(third.moving).toBe(true));
  act(() => third.settle());
  expect(map.ready()).toBe(true);
  map.unmount();
  await waitFor(() =>
    expect(map.devices.every((d) => d.released && d.rendererReleased)).toBe(
      true,
    ),
  );
});
