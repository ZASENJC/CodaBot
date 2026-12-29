import type { Express } from "express";

import route1 from "./routes/cloud/auth/callback";
import route2 from "./routes/cloud/auth/commit";
import route3 from "./routes/cloud/auth/login";
import route4 from "./routes/cloud/auth/logout";
import route5 from "./routes/cloud/auth/me";
import route6 from "./routes/relay/devices";
import route7 from "./routes/relay/open";
import route8 from "./routes/relay/renew";
import route9 from "./routes/relay/toggle";
import route10 from "./routes/settings/get";
import route11 from "./routes/settings/save";

export default (app: Express) => {
  app.use("/api/cloud/auth/callback", route1);
  app.use("/api/cloud/auth/commit", route2);
  app.use("/api/cloud/auth/login", route3);
  app.use("/api/cloud/auth/logout", route4);
  app.use("/api/cloud/auth/me", route5);
  app.use("/api/relay/devices", route6);
  app.use("/api/relay/open", route7);
  app.use("/api/relay/renew", route8);
  app.use("/api/relay/toggle", route9);
  app.use("/api/settings/get", route10);
  app.use("/api/settings/save", route11);
};
