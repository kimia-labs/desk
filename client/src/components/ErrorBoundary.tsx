import { Component, type ReactNode } from "react";

type Props = { /** a change clears the error, e.g. another market was picked */ resetKey?: string; fallback: (retry: () => void) => ReactNode; children: ReactNode };
type State = { failed: boolean; resetKey?: string };

/** Keeps a render crash inside `children`. React logs the error itself. */
export class ErrorBoundary extends Component<Props, State> {
  state: State = { failed: false, resetKey: this.props.resetKey };

  static getDerivedStateFromError(): Partial<State> {
    return { failed: true };
  }

  static getDerivedStateFromProps(props: Props, state: State): Partial<State> | null {
    return props.resetKey === state.resetKey ? null : { failed: false, resetKey: props.resetKey };
  }

  render() {
    return this.state.failed ? this.props.fallback(() => this.setState({ failed: false })) : this.props.children;
  }
}
