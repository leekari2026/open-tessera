import React from "react";
import ReactDOM from "react-dom/client";
import { initI18n } from "./i18n";
import "./styles.css";

// 先读界面语言再加载界面：模块级文案（菜单表、驱动的类型名等）在导入时就会
// 调 `t()`，必须等语言就绪之后再 import App，否则它们会固定在中文。
void initI18n().finally(async () => {
  const { default: App } = await import("./App");
  ReactDOM.createRoot(document.getElementById("root")!).render(
    <React.StrictMode>
      <App />
    </React.StrictMode>,
  );
});
