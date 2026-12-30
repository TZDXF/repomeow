import { createRenderer, type App, type Component } from "vue";

export interface MemoryNode {
  type: string;
  props: Record<string, unknown>;
  children: MemoryNode[];
  parent: MemoryNode | null;
  text: string;
}

function createNode(type: string, text = ""): MemoryNode {
  return { type, props: {}, children: [], parent: null, text };
}

/** 纯内存 Vue 渲染器:node 环境下挂载组件并触发真实 vnode 事件/验证响应式 DOM 更新,无需 jsdom。 */
export function mountMemory<T>(component: Component, props: T) {
  const root = createNode("root");
  const renderer = createRenderer<MemoryNode, MemoryNode>({
    patchProp(el, key, _prev, next) {
      el.props[key] = next;
    },
    insert(child, parent, anchor) {
      if (child.parent) {
        child.parent.children = child.parent.children.filter((c) => c !== child);
      }
      child.parent = parent;
      const index = anchor ? parent.children.indexOf(anchor) : -1;
      if (index === -1) {
        parent.children.push(child);
      } else {
        parent.children.splice(index, 0, child);
      }
    },
    remove(child) {
      if (child.parent) {
        child.parent.children = child.parent.children.filter((c) => c !== child);
      }
      child.parent = null;
    },
    createElement(type) {
      return createNode(type);
    },
    createText(text) {
      return createNode("#text", text);
    },
    createComment(text) {
      return createNode("#comment", text);
    },
    setText(node, text) {
      node.text = text;
    },
    setElementText(node, text) {
      const child = createNode("#text", text);
      child.parent = node;
      node.children = text ? [child] : [];
      node.text = text;
    },
    insertStaticContent(content, parent, anchor) {
      const node = createNode("#text", content);
      const index = anchor ? parent.children.indexOf(anchor) : -1;
      node.parent = parent;
      if (index === -1) {
        parent.children.push(node);
      } else {
        parent.children.splice(index, 0, node);
      }
      return [node, node];
    },
    parentNode(node) {
      return node.parent;
    },
    nextSibling(node) {
      if (!node.parent) {
        return null;
      }
      const siblings = node.parent.children,
        index = siblings.indexOf(node);
      return index === -1 ? null : (siblings[index + 1] ?? null);
    },
  });
  const app: App = renderer.createApp(component, props as Record<string, unknown>);
  const vm = app.mount(root);
  return {
    app,
    vm,
    root,
    findAll(predicate: (node: MemoryNode) => boolean): MemoryNode[] {
      const out: MemoryNode[] = [];
      const walk = (node: MemoryNode) => {
        if (predicate(node)) {
          out.push(node);
        }
        for (const child of node.children) {
          walk(child);
        }
      };
      walk(root);
      return out;
    },
    text(): string {
      const parts: string[] = [];
      const walk = (node: MemoryNode) => {
        if (node.type === "#text") {
          parts.push(node.text);
        }
        for (const child of node.children) {
          walk(child);
        }
      };
      walk(root);
      return parts.join("");
    },
    unmount() {
      app.unmount();
    },
  };
}
