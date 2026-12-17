import type { ButtonHTMLAttributes, ReactNode } from "react";
import { BUTTON, LARGE } from "../ui";

interface Props extends Omit<ButtonHTMLAttributes<HTMLButtonElement>, "className"> {
  variant?: keyof typeof BUTTON;
  large?: boolean;
  children: ReactNode;
}

export function Button({ variant = "default", large = false, children, type = "button", ...rest }: Props) {
  return (
    <button type={type} className={`${BUTTON[variant]}${large ? ` ${LARGE}` : ""}`} {...rest}>
      {children}
    </button>
  );
}
