import type { PinnedCommand } from "@/types";
import { orderCards } from "@/lib/command-cards";

type LegacyPin = Pick<PinnedCommand, "id" | "project_id">;
interface LegacyImport {
  projectId: number;
  cards: { id: number; name?: string; description?: string; icon?: string }[];
  order: number[];
}

/** 只迁移当前数据根中仍存在的标记，提交成功才删除旧键。失败时下次启动重试。 */
export async function importLegacyCards(
  storage: Pick<Storage, "getItem" | "removeItem">,
  pins: LegacyPin[],
  write: (payload: LegacyImport) => Promise<void>,
) {
  for (const projectId of new Set(pins.map((p) => p.project_id))) {
    const styleKey = `repomeow.command-cards.${projectId}`,
      orderKey = `repomeow.command-order.${projectId}`,
      styleText = storage.getItem(styleKey),
      orderText = storage.getItem(orderKey);
    if (!styleText && !orderText) {
      continue;
    }
    try {
      const styles = JSON.parse(styleText ?? "{}"),
        order = JSON.parse(orderText ?? "[]");
      if (
        !styles ||
        typeof styles !== "object" ||
        Array.isArray(styles) ||
        !Array.isArray(order) ||
        !order.every(Number.isSafeInteger)
      ) {
        continue;
      }
      const current = pins.filter((p) => p.project_id === projectId),
        cards = current
          .filter((p) => styles[p.id])
          .map(({ id }) => {
            const { name, description, icon } = styles[id];
            return { id, name, description, icon };
          }),
        hasOrder = current.some((p) => order.includes(p.id));
      if (cards.length || hasOrder) {
        await write({
          projectId,
          cards,
          order: hasOrder ? orderCards(current, order).map((p) => p.id) : [],
        });
      }
      if (cards.length || !Object.keys(styles).length) {
        storage.removeItem(styleKey);
      }
      if (hasOrder || !order.length) {
        storage.removeItem(orderKey);
      }
    } catch (error) {
      console.warn("Failed to import command cards", projectId, error);
    }
  }
}
