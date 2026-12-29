import type { Express } from "express";

import route1 from "./routes/cloud/auth/callback";
import route2 from "./routes/cloud/auth/login";
import route3 from "./routes/cloud/auth/logout";
import route4 from "./routes/cloud/auth/me";
import route5 from "./routes/cloud/auth/sites";
import route6 from "./routes/media/asset";
import route7 from "./routes/media/generate";
import route8 from "./routes/media/models";
import route9 from "./routes/media/status";

export default (app: Express) => {
  app.use("/api/cloud/auth/callback", route1);
  app.use("/api/cloud/auth/login", route2);
  app.use("/api/cloud/auth/logout", route3);
  app.use("/api/cloud/auth/me", route4);
  app.use("/api/cloud/auth/sites", route5);
  app.use("/api/media/asset", route6);
  app.use("/api/media/generate", route7);
  app.use("/api/media/models", route8);
  app.use("/api/media/status", route9);
};
