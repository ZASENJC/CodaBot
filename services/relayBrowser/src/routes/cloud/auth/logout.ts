import { Router } from "express";
import { runtimeFor } from "@/runtime";
import { error, success } from "@coda/server-kit/response";

export default Router().post("/", async (req, res) => {
  const runtime = runtimeFor(req);
  let token: string;
  try { token = runtime.http.readToken(req); }
  catch (cause) { runtime.http.clearSession(res); throw cause; }
  const expected = req.get("x-coda-user");
  const user = await runtime.identity.sessionUser(token);
  if (!expected || (user && (user.id !== expected || user.tenant !== req.get("x-coda-tenant")))) {
    res.set("x-coda-identity", "mismatch");
    return void res.status(409).json(error("页面登录身份已变化，请刷新后再操作", null, 409));
  }
  try {
    const result = await runtime.identity.logout(token);
    runtime.http.clearSession(res);
    res.json(success(result));
  } catch (cause) {
    runtime.http.clearSession(res);
    throw cause;
  }
});
