import { Router } from "express";
import { sessionFor } from "@/runtime";
import { success } from "@coda/server-kit/response";

export default Router().get("/", (req, res) => {
  const session = sessionFor(req);
  res.json(success({
    id: session.userId,
    username: session.profile.username,
    displayName: session.profile.displayName,
    issuer: session.profile.issuer,
    ...(session.profile.tenant ? { tenant: session.profile.tenant } : {}),
  }));
});
