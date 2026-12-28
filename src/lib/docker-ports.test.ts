import { beforeEach, describe, expect, it, vi } from "vitest";
import { openUrl } from "@tauri-apps/plugin-opener";
import { toast } from "vue-sonner";
import type { ComposeFile, ComposePort } from "@/types";
import { composePortUrl, composePortsForPin, openComposePort } from "./docker-ports";

vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn() }));
vi.mock("vue-sonner", () => ({ toast: { error: vi.fn() } }));

const port = (published: number, target: number): ComposePort => ({ published, target }),
  files: ComposeFile[] = [
    {
      path: "deploy/compose.yml",
      file_name: "compose.yml",
      services: [
        { name: "web", ports: [port(8080, 80), port(8443, 443)] },
        { name: "api", ports: [port(3000, 3000), port(8080, 8081)] },
      ],
    },
    {
      path: "compose.yml",
      file_name: "compose.yml",
      services: [{ name: "other", ports: [port(9000, 9000)] }],
    },
  ];

describe("docker compose 可访问端口", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(openUrl).mockResolvedValue(undefined);
  });

  it("URL 使用宿主机发布端口而非容器内部端口", () => {
    expect(composePortUrl(port(8080, 80))).toBe("http://localhost:8080");
    expect(composePortUrl(8443)).toBe("http://localhost:8443");
  });

  it("打开端口调用系统 opener 打开 http://localhost:<published>,失败时 toast 报错", async () => {
    await openComposePort(port(8080, 80));
    expect(openUrl).toHaveBeenCalledTimes(1);
    expect(openUrl).toHaveBeenCalledWith("http://localhost:8080");

    vi.mocked(openUrl).mockRejectedValueOnce(new Error("no browser"));
    await openComposePort(3000);
    expect(toast.error).toHaveBeenCalledTimes(1);
  });

  it("composeService 只返回对应文件对应服务的端口,不混入同名文件其他服务或其他文件端口", () => {
    expect(
      composePortsForPin({ kind: "composeService", target_key: "deploy/compose.yml\nweb" }, files),
    ).toEqual([
      { published: 8080, mappings: [{ service: "web", target: 80 }] },
      { published: 8443, mappings: [{ service: "web", target: 443 }] },
    ]);
    expect(
      composePortsForPin({ kind: "composeService", target_key: "compose.yml\nweb" }, files),
    ).toEqual([]);
  });

  it("composeFile 聚合该文件全部服务端口并按发布端口去重升序", () => {
    expect(
      composePortsForPin({ kind: "composeFile", target_key: "deploy/compose.yml" }, files),
    ).toEqual([
      { published: 3000, mappings: [{ service: "api", target: 3000 }] },
      {
        published: 8080,
        mappings: [
          { service: "web", target: 80 },
          { service: "api", target: 8081 },
        ],
      },
      { published: 8443, mappings: [{ service: "web", target: 443 }] },
    ]);
  });

  it("无端口、非 compose 卡片或无效发布端口不返回入口", () => {
    const noPorts: ComposeFile[] = [
      { path: "empty.yml", file_name: "empty.yml", services: [{ name: "db", ports: [] }] },
      {
        path: "invalid.yml",
        file_name: "invalid.yml",
        services: [{ name: "bad", ports: [port(0, 80), port(-1, 80)] }],
      },
    ];
    expect(
      composePortsForPin({ kind: "composeService", target_key: "empty.yml\ndb" }, noPorts),
    ).toEqual([]);
    expect(
      composePortsForPin({ kind: "composeService", target_key: "invalid.yml\nbad" }, noPorts),
    ).toEqual([]);
    expect(composePortsForPin({ kind: "packageScript", target_key: "web\ndev" }, files)).toEqual(
      [],
    );
    expect(
      composePortsForPin({ kind: "composeAction", target_key: "deploy/compose.yml\nweb" }, files),
    ).toEqual([]);
    expect(composePortsForPin({ kind: "composeFile", target_key: "missing.yml" }, files)).toEqual(
      [],
    );
  });
});
