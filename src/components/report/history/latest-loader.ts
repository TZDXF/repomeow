export interface LatestLoaderHandlers<T> {
  apply: (value: T) => void;
  onError?: (error: unknown) => void;
  onSettled?: () => void;
}

/**
 * 同一资源只保留最新一次请求的加载器:
 * - 相同参数 key 的在途请求直接复用同一个 Promise(合并 `report://generated`、CLI 同步事件与 watch 同时触发的重复 invoke);
 * - 不同参数 key 后发覆盖先发,过期响应或过期错误不会写入状态、也不会提前结束最新请求的 loading;
 * - dispose 后不再回调,避免组件卸载后迟到响应触发 toast/更新。
 */
export function createLatestLoader<T, K = string>(fetcher: (key: K) => Promise<T>) {
  let token = 0,
    disposed = false;
  const inFlight = new Map<string, Promise<T>>();

  function load(key: K, handlers: LatestLoaderHandlers<T>): Promise<void> {
    if (disposed) {
      return Promise.resolve();
    }
    const myToken = ++token,
      mapKey = JSON.stringify(key);
    let promise = inFlight.get(mapKey);
    if (!promise) {
      promise = fetcher(key);
      inFlight.set(mapKey, promise);
      const current = promise;
      void current.then(
        () => {
          if (inFlight.get(mapKey) === current) {
            inFlight.delete(mapKey);
          }
        },
        () => {
          if (inFlight.get(mapKey) === current) {
            inFlight.delete(mapKey);
          }
        },
      );
    }
    return promise.then(
      (value) => {
        if (disposed || myToken !== token) {
          return;
        }
        handlers.apply(value);
        handlers.onSettled?.();
      },
      (error: unknown) => {
        if (disposed || myToken !== token) {
          return;
        }
        handlers.onError?.(error);
        handlers.onSettled?.();
      },
    );
  }

  function dispose() {
    disposed = true;
    token++;
  }

  return { load, dispose };
}
