type Props = {
  name:
    | "database"
    | "table"
    | "view"
    | "query"
    | "play"
    | "stop"
    | "stepInto"
    | "stepOver"
    | "refresh"
    | "plus"
    | "chevron"
    | "close"
    | "folder"
    | "function"
    | "user"
    | "backup"
    | "clock"
    | "model"
    | "diagram"
    | "chart"
    | "key"
    | "ai"
    | "settings";
  size?: number;
  className?: string;
};

export function Icon({ name, size = 14, className }: Props) {
  const common = {
    width: size,
    height: size,
    viewBox: "0 0 16 16",
    fill: "none",
    stroke: "currentColor",
    strokeWidth: 1.5,
    strokeLinecap: "round" as const,
    strokeLinejoin: "round" as const,
    className,
    "aria-hidden": true,
  };

  switch (name) {
    case "database":
      return (
        <svg {...common}>
          <ellipse cx="8" cy="3.5" rx="5" ry="2" />
          <path d="M3 3.5v9c0 1.1 2.2 2 5 2s5-.9 5-2v-9" />
          <path d="M3 8c0 1.1 2.2 2 5 2s5-.9 5-2" />
        </svg>
      );
    case "table":
      return (
        <svg {...common}>
          <rect x="2" y="2.5" width="12" height="11" rx="1.5" />
          <path d="M2 6h12M6 6v7.5M10 6v7.5" />
        </svg>
      );
    case "view":
      return (
        <svg {...common}>
          <path d="M1.5 8s2.4-4 6.5-4 6.5 4 6.5 4-2.4 4-6.5 4S1.5 8 1.5 8Z" />
          <circle cx="8" cy="8" r="1.8" />
        </svg>
      );
    case "query":
      return (
        <svg {...common}>
          <path d="M5 4 2 8l3 4" />
          <path d="m11 4 3 4-3 4" />
          <path d="M8.5 3.5 7 12.5" />
        </svg>
      );
    case "play":
      return (
        <svg {...common}>
          <path d="M4.5 2.8 13 8l-8.5 5.2V2.8Z" fill="currentColor" stroke="none" />
        </svg>
      );
    case "stop":
      return (
        <svg {...common}>
          <rect x="3.5" y="3.5" width="9" height="9" rx="1" fill="currentColor" stroke="none" />
        </svg>
      );
    case "stepInto":
      // 箭头落到下方的点上：进入这一行调用的函数。
      return (
        <svg {...common}>
          <path d="M8 2.5v6.5" />
          <path d="m5 6.5 3 3 3-3" />
          <circle cx="8" cy="12.5" r="1.4" fill="currentColor" stroke="none" />
        </svg>
      );
    case "stepOver":
      // 箭头从这一行上方绕过去：执行完这一行，停在下一行。
      return (
        <svg {...common}>
          <path d="M3 9.5c0-3.6 2.6-6 6-6h2.5" />
          <path d="m9.5 1.5 2.5 2-2.5 2" />
          <circle cx="4.5" cy="12.5" r="1.4" fill="currentColor" stroke="none" />
        </svg>
      );
    case "refresh":
      return (
        <svg {...common}>
          <path d="M13 8a5 5 0 1 1-1.5-3.5" />
          <path d="M13 2.5V5h-2.5" />
        </svg>
      );
    case "plus":
      return (
        <svg {...common}>
          <path d="M8 3v10M3 8h10" />
        </svg>
      );
    case "chevron":
      return (
        <svg {...common}>
          <path d="m6 4 4 4-4 4" />
        </svg>
      );
    case "close":
      return (
        <svg {...common}>
          <path d="m4 4 8 8M12 4l-8 8" />
        </svg>
      );
    case "folder":
      return (
        <svg {...common}>
          <path d="M2 4.5A1.5 1.5 0 0 1 3.5 3h2.7l1.3 1.5h4A1.5 1.5 0 0 1 13 6v5.5A1.5 1.5 0 0 1 11.5 13h-8A1.5 1.5 0 0 1 2 11.5v-7Z" />
        </svg>
      );
    case "function":
      return (
        <svg {...common}>
          <path d="M9.5 2.5c-1.6 0-2.3 1-2.7 2.7L5.6 10c-.4 1.7-1.1 2.5-2.6 2.5" />
          <path d="M4.2 6h4.4" />
          <path d="m10 9 3 4M13 9l-3 4" />
        </svg>
      );
    case "user":
      return (
        <svg {...common}>
          <circle cx="8" cy="5" r="2.6" />
          <path d="M2.8 13.5c.6-2.4 2.7-3.8 5.2-3.8s4.6 1.4 5.2 3.8" />
        </svg>
      );
    case "backup":
      return (
        <svg {...common}>
          <ellipse cx="7" cy="3.5" rx="4.5" ry="1.8" />
          <path d="M2.5 3.5v6c0 1 2 1.8 4.5 1.8 1 0 1.9-.1 2.6-.4" />
          <path d="M12.5 8.5v3.2" />
          <path d="m10.8 10.4 1.7-1.7 1.7 1.7" />
        </svg>
      );
    case "clock":
      return (
        <svg {...common}>
          <circle cx="8" cy="8" r="5.8" />
          <path d="M8 4.6V8l2.4 1.6" />
        </svg>
      );
    case "model":
      return (
        <svg {...common}>
          <rect x="1.8" y="2.2" width="4.4" height="3.4" rx="0.8" />
          <rect x="9.8" y="2.2" width="4.4" height="3.4" rx="0.8" />
          <rect x="5.8" y="10.4" width="4.4" height="3.4" rx="0.8" />
          <path d="M4 5.6v2.2h8V5.6M8 7.8v2.6" />
        </svg>
      );
    case "diagram":
      // 两张表连到同一张表：ER 图里的外键关系。
      return (
        <svg {...common}>
          <rect x="1.8" y="2.2" width="5" height="4" rx="0.8" />
          <rect x="1.8" y="9.8" width="5" height="4" rx="0.8" />
          <rect x="9.6" y="6" width="4.8" height="4" rx="0.8" />
          <path d="M6.8 4.2h1.6v3.6h1.2M6.8 11.8h1.6V8.4" />
        </svg>
      );
    case "chart":
      return (
        <svg {...common}>
          <path d="M2 13.5V2.5M2 13.5h12" />
          <rect x="4" y="8" width="2.2" height="3.6" />
          <rect x="7.4" y="5" width="2.2" height="6.6" />
          <rect x="10.8" y="3" width="2.2" height="8.6" />
        </svg>
      );
    case "key":
      return (
        <svg {...common}>
          <circle cx="5" cy="8" r="2.6" />
          <path d="M7.6 8H14M12 8v2.2M10.2 8v1.6" />
        </svg>
      );
    case "ai":
      // 四角星 + 一个小星：AI 助手的通用标识。
      return (
        <svg {...common}>
          <path d="M6.2 2.2 7.4 5.6l3.4 1.2-3.4 1.2-1.2 3.4-1.2-3.4L1.6 6.8l3.4-1.2Z" />
          <path d="M12.2 9.2 12.8 11l1.8.6-1.8.6-.6 1.8-.6-1.8-1.8-.6 1.8-.6Z" />
        </svg>
      );
    case "settings":
      return (
        <svg {...common}>
          <path d="M2.5 4.5h4M9.5 4.5h4M2.5 11.5h4M9.5 11.5h4" />
          <circle cx="8" cy="4.5" r="1.6" />
          <circle cx="8" cy="11.5" r="1.6" />
        </svg>
      );
  }
}