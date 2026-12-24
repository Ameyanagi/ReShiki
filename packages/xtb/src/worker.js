// One module instance per worker. WebAssembly owns all state including the
// previous SCF solution. The host can terminate us even during a synchronous SCF.
import init, { Protocol, calculate, runJob } from "./reshiki_xtb_web.js";

let session;
self.onmessage = async ({ data: { operation, input } }) => {
  try {
    if (!session) await init();
    let value;
    switch (operation) {
      case "exchange":
        session ??= new Protocol();
        value = session.exchange(input);
        break;
      case "calculate":
        value = calculate(input);
        break;
      case "job":
        value = runJob(input);
        break;
      default:
        throw new Error("Unknown browser xTB request");
    }
    self.postMessage({ value, closed: session?.closed ?? true }, [value.buffer]);
  } catch (error) {
    const message =
      error instanceof WebAssembly.RuntimeError
        ? "The xTB worker stopped. Try a smaller molecule or a desktop calculation."
        : String(error?.message ?? error);
    self.postMessage({ error: message });
  }
};
