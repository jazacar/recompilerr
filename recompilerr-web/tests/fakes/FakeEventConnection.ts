export interface FakeEventConnection {
  url: string;
  headers: Headers;
  isOpen: boolean;
  send: (text: string) => void;
  close: () => void;
}
