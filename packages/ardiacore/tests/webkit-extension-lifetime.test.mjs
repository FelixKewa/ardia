import test from "node:test";
import { runAgainstWebKit } from "./webkit-extension-harness.mjs";

test("open pages recover when an extension is loaded again", (t) => runAgainstWebKit(t, "webkit-extension-reload"));

test("a background stays awake only while a page runs the extension, so slow requests are answered", (t) => runAgainstWebKit(t, "webkit-extension-keepalive"));
