import { useCallback, useRef, useState } from "react";
import type { UserNameAnswer, UserNameQuestion } from "../ui/UserNameDialog";

interface UserRequest extends UserNameQuestion {
  id: number;
  resolve: (answer: UserNameAnswer | null) => void;
}

/** "Log in as" questions (sessions without a user name, "Connect as…"), one at a time. */
export function useUserPrompts() {
  const [requests, setRequests] = useState<UserRequest[]>([]);
  const nextId = useRef(1);

  /** Resolves to the typed name, or null when the user cancels. */
  const askUser = useCallback(
    (question: UserNameQuestion) =>
      new Promise<UserNameAnswer | null>((resolve) =>
        setRequests((q) => [...q, { ...question, id: nextId.current++, resolve }]),
      ),
    [],
  );

  const userRequest = requests[0] ?? null;
  const answerUser = useCallback(
    (answer: UserNameAnswer | null) => {
      if (!userRequest) return;
      setRequests((q) => q.filter((r) => r.id !== userRequest.id));
      userRequest.resolve(answer);
    },
    [userRequest],
  );

  return { userRequest, askUser, answerUser };
}
