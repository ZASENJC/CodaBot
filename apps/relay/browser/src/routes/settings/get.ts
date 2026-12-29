import { Router } from "express";
import { runtimeFor, sessionFor } from "@/runtime";
import { success } from "@coda/server-kit/response";

export default Router().get("/", (req, res) => {
  res.set("Cache-Control", "no-store").json(success(runtimeFor(req).workbenchSettings.get(sessionFor(req))));
});
