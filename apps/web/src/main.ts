import { createApp } from "vue";
import "@coda/tokens/tokens.css";
import "@coda/tokens/autoDark.css";
import "@vue-flow/core/dist/style.css";
import "@vue-flow/core/dist/theme-default.css";
import app from "./app.vue";
import "./style.scss";

createApp(app).mount("#app");
