import { createNodeConfig } from "@coda/nodes-scaffold";

export default createNodeConfig({
  name: "director3dNode",
  displayName: "3D导演台",
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/CodaBot",
  environments: ["desktop", "web"],
}, import.meta.url);
