/* The agent of oxabl-schema. It reads OXS1 lines on stdin and answers on
   stdout. Every database access is dynamic, so the program compiles with no
   database connected. No text of a request reaches a query: names are checked
   against the buffer, and search words are letters and digits only. */

DEFINE VARIABLE gcTab       AS CHARACTER NO-UNDO.
DEFINE VARIABLE gcSafe      AS CHARACTER NO-UNDO.
DEFINE VARIABLE glQuit      AS LOGICAL   NO-UNDO.
DEFINE VARIABLE glReadOnly  AS LOGICAL   NO-UNDO INITIAL TRUE.
DEFINE VARIABLE gcScratch   AS CHARACTER NO-UNDO INITIAL "".
DEFINE VARIABLE gcToken     AS CHARACTER NO-UNDO INITIAL "none".
DEFINE VARIABLE giTemp      AS INTEGER   NO-UNDO.
/* The formats that the session started with, which a script of a person runs in. */
DEFINE VARIABLE gcNumSep     AS CHARACTER NO-UNDO.
DEFINE VARIABLE gcNumPoint   AS CHARACTER NO-UNDO.
DEFINE VARIABLE gcDateFormat AS CHARACTER NO-UNDO.
DEFINE VARIABLE giTextMax   AS INTEGER   NO-UNDO INITIAL 1000.
DEFINE VARIABLE giRawMax    AS INTEGER   NO-UNDO INITIAL 256.
DEFINE VARIABLE giHitMax    AS INTEGER   NO-UNDO INITIAL 200.
DEFINE VARIABLE giRowsMax   AS INTEGER   NO-UNDO INITIAL 500.
DEFINE VARIABLE giOutputMax AS INTEGER   NO-UNDO INITIAL 10000.
DEFINE VARIABLE giTablesMax AS INTEGER   NO-UNDO INITIAL 32767.
DEFINE VARIABLE giListMax   AS INTEGER   NO-UNDO INITIAL 100000.

DEFINE STREAM sIn.
DEFINE STREAM sFile.

DEFINE TEMP-TABLE ttTab NO-UNDO
    FIELD iNum   AS INTEGER
    FIELD cName  AS CHARACTER
    FIELD iRecid AS INT64
    INDEX ixNum IS UNIQUE PRIMARY iNum
    INDEX ixRecid iRecid.

DEFINE TEMP-TABLE ttIdx NO-UNDO
    FIELD iNum   AS INTEGER
    FIELD cTable AS CHARACTER
    FIELD cName  AS CHARACTER
    INDEX ixNum IS UNIQUE PRIMARY iNum.

DEFINE TEMP-TABLE ttCol NO-UNDO
    FIELD iPos  AS INTEGER
    FIELD hFld  AS HANDLE
    FIELD iExt  AS INTEGER
    INDEX ixPos IS UNIQUE PRIMARY iPos.

DEFINE TEMP-TABLE ttRow NO-UNDO
    FIELD iSeq   AS INTEGER
    FIELD rRow   AS ROWID
    INDEX ixSeq IS UNIQUE PRIMARY iSeq.

FUNCTION wireBytes RETURNS CHARACTER (INPUT pcValue AS CHARACTER):
    DEFINE VARIABLE mp    AS MEMPTR    NO-UNDO.
    DEFINE VARIABLE cOut  AS CHARACTER NO-UNDO.
    DEFINE VARIABLE iLen  AS INTEGER   NO-UNDO.
    DEFINE VARIABLE i     AS INTEGER   NO-UNDO.
    DEFINE VARIABLE iByte AS INTEGER   NO-UNDO.

    IF pcValue = ? THEN RETURN "".
    IF TRIM(pcValue, gcSafe) = "" THEN RETURN pcValue.
    iLen = LENGTH(pcValue, "RAW").
    SET-SIZE(mp) = iLen + 1.
    PUT-STRING(mp, 1) = pcValue.
    DO i = 1 TO iLen:
        iByte = GET-BYTE(mp, i).
        IF iByte >= 32 AND iByte <= 126 AND iByte <> 37 THEN
            cOut = cOut + CHR(iByte).
        ELSE
            cOut = cOut + "%"
                 + SUBSTRING("0123456789ABCDEF", INTEGER(TRUNCATE(iByte / 16, 0)) + 1, 1)
                 + SUBSTRING("0123456789ABCDEF", (iByte MODULO 16) + 1, 1).
    END.
    SET-SIZE(mp) = 0.
    RETURN cOut.
END FUNCTION.

/* Text of the session, sent as UTF-8. */
FUNCTION toWire RETURNS CHARACTER (INPUT pcValue AS CHARACTER):
    IF pcValue = ? THEN RETURN "".
    IF TRIM(pcValue, gcSafe) = "" THEN RETURN pcValue.
    RETURN wireBytes(CODEPAGE-CONVERT(pcValue, "UTF-8", SESSION:CPINTERNAL)).
END FUNCTION.

/* A value that may be unknown: "?" or "=" and the text. */
FUNCTION toValue RETURNS CHARACTER (INPUT pcValue AS CHARACTER):
    IF pcValue = ? THEN RETURN "?".
    RETURN "=" + toWire(pcValue).
END FUNCTION.

FUNCTION toNumber RETURNS CHARACTER (INPUT piValue AS INT64):
    IF piValue = ? THEN RETURN "?".
    RETURN STRING(piValue).
END FUNCTION.

/* The bytes of a field, unchanged. */
FUNCTION fromWire RETURNS CHARACTER (INPUT pcValue AS CHARACTER):
    DEFINE VARIABLE mp    AS MEMPTR    NO-UNDO.
    DEFINE VARIABLE cOut  AS CHARACTER NO-UNDO.
    DEFINE VARIABLE iLen  AS INTEGER   NO-UNDO.
    DEFINE VARIABLE i     AS INTEGER   NO-UNDO INITIAL 1.
    DEFINE VARIABLE n     AS INTEGER   NO-UNDO INITIAL 0.
    DEFINE VARIABLE iByte AS INTEGER   NO-UNDO.

    IF INDEX(pcValue, "%") = 0 THEN RETURN pcValue.
    iLen = LENGTH(pcValue, "RAW").
    SET-SIZE(mp) = iLen + 1.
    DO WHILE i <= iLen:
        IF SUBSTRING(pcValue, i, 1) = "%" THEN DO:
            iByte = (INDEX("0123456789ABCDEF", UPPER(SUBSTRING(pcValue, i + 1, 1))) - 1) * 16
                  + (INDEX("0123456789ABCDEF", UPPER(SUBSTRING(pcValue, i + 2, 1))) - 1).
            i = i + 3.
        END.
        ELSE DO:
            iByte = ASC(SUBSTRING(pcValue, i, 1)).
            i = i + 1.
        END.
        n = n + 1.
        PUT-BYTE(mp, n) = iByte.
    END.
    PUT-BYTE(mp, n + 1) = 0.
    cOut = GET-STRING(mp, 1).
    SET-SIZE(mp) = 0.
    RETURN cOut.
END FUNCTION.

/* A field as text of the session. */
FUNCTION fromText RETURNS CHARACTER (INPUT pcValue AS CHARACTER):
    DEFINE VARIABLE cRaw AS CHARACTER NO-UNDO.

    cRaw = fromWire(pcValue).
    IF TRIM(cRaw, gcSafe) = "" THEN RETURN cRaw.
    RETURN CODEPAGE-CONVERT(cRaw, SESSION:CPINTERNAL, "UTF-8").
END FUNCTION.

FUNCTION wireField RETURNS CHARACTER (INPUT pcLine AS CHARACTER, INPUT piNumber AS INTEGER):
    IF NUM-ENTRIES(pcLine, gcTab) < piNumber THEN RETURN "".
    RETURN ENTRY(piNumber, pcLine, gcTab).
END FUNCTION.

FUNCTION isName RETURNS LOGICAL (INPUT pcName AS CHARACTER):
    IF pcName = ? OR pcName = "" OR LENGTH(pcName) > 32 THEN RETURN FALSE.
    RETURN TRIM(pcName, "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-#$%&") = "".
END FUNCTION.

FUNCTION decimalText RETURNS CHARACTER (INPUT pdValue AS DECIMAL):
    DEFINE VARIABLE cText AS CHARACTER NO-UNDO.

    cText = STRING(pdValue).
    IF cText BEGINS "." THEN cText = "0" + cText.
    ELSE IF cText BEGINS "-." THEN cText = "-0" + SUBSTRING(cText, 2).
    RETURN cText.
END FUNCTION.

/* A field of a VST or of the metaschema that this release may lack. */
FUNCTION vstField RETURNS HANDLE (INPUT phBuf AS HANDLE, INPUT pcName AS CHARACTER):
    DEFINE VARIABLE hFld AS HANDLE NO-UNDO.

    IF NOT VALID-HANDLE(phBuf) THEN RETURN ?.
    hFld = phBuf:BUFFER-FIELD(pcName) NO-ERROR.
    IF NOT VALID-HANDLE(hFld) THEN RETURN ?.
    RETURN hFld.
END FUNCTION.

FUNCTION vstInt RETURNS INT64 (INPUT phBuf AS HANDLE, INPUT pcName AS CHARACTER):
    DEFINE VARIABLE hFld AS HANDLE NO-UNDO.
    DEFINE VARIABLE iValue AS INT64 NO-UNDO.

    hFld = vstField(phBuf, pcName).
    IF hFld = ? OR NOT phBuf:AVAILABLE THEN RETURN ?.
    iValue = INT64(hFld:BUFFER-VALUE) NO-ERROR.
    IF ERROR-STATUS:ERROR THEN RETURN ?.
    RETURN iValue.
END FUNCTION.

FUNCTION vstText RETURNS CHARACTER (INPUT phBuf AS HANDLE, INPUT pcName AS CHARACTER):
    DEFINE VARIABLE hFld AS HANDLE NO-UNDO.

    hFld = vstField(phBuf, pcName).
    IF hFld = ? OR NOT phBuf:AVAILABLE THEN RETURN ?.
    RETURN STRING(hFld:BUFFER-VALUE).
END FUNCTION.

/* A buffer for a table of the first database, or ? when it has none. */
FUNCTION dbBuffer RETURNS HANDLE (INPUT pcTable AS CHARACTER):
    DEFINE VARIABLE hBuf AS HANDLE NO-UNDO.

    IF NUM-DBS < 1 THEN RETURN ?.
    CREATE BUFFER hBuf FOR TABLE LDBNAME(1) + "." + pcTable NO-ERROR.
    IF NOT VALID-HANDLE(hBuf) THEN RETURN ?.
    RETURN hBuf.
END FUNCTION.

FUNCTION openQuery RETURNS HANDLE (INPUT phBuf AS HANDLE, INPUT pcWhere AS CHARACTER):
    DEFINE VARIABLE hQuery AS HANDLE NO-UNDO.

    CREATE QUERY hQuery.
    hQuery:SET-BUFFERS(phBuf).
    hQuery:QUERY-PREPARE("FOR EACH " + phBuf:NAME + " NO-LOCK " + pcWhere) NO-ERROR.
    IF ERROR-STATUS:ERROR THEN RETURN ?.
    hQuery:QUERY-OPEN() NO-ERROR.
    IF ERROR-STATUS:ERROR THEN RETURN ?.
    RETURN hQuery.
END FUNCTION.

FUNCTION nextRecord RETURNS LOGICAL (INPUT phQuery AS HANDLE):
    phQuery:GET-NEXT(NO-LOCK) NO-ERROR.
    RETURN NOT phQuery:QUERY-OFF-END.
END FUNCTION.

PROCEDURE sendLine:
    DEFINE INPUT PARAMETER pcLine AS CHARACTER NO-UNDO.

    IF pcLine = ? THEN pcLine = "ERROR" + gcTab + "unknown value in a reply".
    PUT UNFORMATTED "OXS1" + gcTab + pcLine SKIP.
END PROCEDURE.

PROCEDURE refuseWith:
    DEFINE INPUT PARAMETER pcText AS CHARACTER NO-UNDO.

    RUN sendLine("REFUSED" + gcTab + toWire(pcText)).
END PROCEDURE.

PROCEDURE readLine:
    DEFINE OUTPUT PARAMETER pcLine AS CHARACTER NO-UNDO.
    DEFINE OUTPUT PARAMETER plEnd  AS LOGICAL   NO-UNDO INITIAL TRUE.

    DO ON ENDKEY UNDO, LEAVE ON ERROR UNDO, LEAVE:
        IF OPSYS = "WIN32" THEN IMPORT UNFORMATTED pcLine.
        ELSE IMPORT STREAM sIn UNFORMATTED pcLine.
        pcLine = RIGHT-TRIM(pcLine, CHR(13)).
        plEnd = FALSE.
    END.
END PROCEDURE.

/* Copies TEXT and PART lines up to END into the file pcFile. plRaw keeps the
   bytes as they came, else they become text of the session. */
PROCEDURE receiveText:
    DEFINE INPUT  PARAMETER pcFile AS CHARACTER NO-UNDO.
    DEFINE INPUT  PARAMETER plRaw  AS LOGICAL   NO-UNDO.
    DEFINE OUTPUT PARAMETER plOk   AS LOGICAL   NO-UNDO INITIAL FALSE.

    DEFINE VARIABLE cLine AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cKind AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cText AS CHARACTER NO-UNDO.
    DEFINE VARIABLE lEnd  AS LOGICAL   NO-UNDO.

    IF plRaw THEN OUTPUT STREAM sFile TO VALUE(pcFile) NO-CONVERT.
    ELSE OUTPUT STREAM sFile TO VALUE(pcFile).
    REPEAT:
        RUN readLine(OUTPUT cLine, OUTPUT lEnd).
        IF lEnd THEN DO:
            glQuit = TRUE.
            LEAVE.
        END.
        cKind = wireField(cLine, 2).
        IF cKind = "END" THEN DO:
            plOk = TRUE.
            LEAVE.
        END.
        IF cKind <> "TEXT" AND cKind <> "PART" THEN LEAVE.
        cText = IF plRaw THEN fromWire(wireField(cLine, 3)) ELSE fromText(wireField(cLine, 3)).
        IF cKind = "TEXT" THEN PUT STREAM sFile UNFORMATTED cText SKIP.
        ELSE PUT STREAM sFile UNFORMATTED cText.
    END.
    OUTPUT STREAM sFile CLOSE.
END PROCEDURE.

PROCEDURE sendFile:
    DEFINE INPUT PARAMETER pcFile AS CHARACTER NO-UNDO.
    DEFINE INPUT PARAMETER plRaw  AS LOGICAL   NO-UNDO.
    DEFINE INPUT PARAMETER piMax  AS INTEGER   NO-UNDO.

    DEFINE VARIABLE cLine AS CHARACTER NO-UNDO.
    DEFINE VARIABLE n     AS INTEGER   NO-UNDO.

    FILE-INFO:FILE-NAME = pcFile.
    IF FILE-INFO:FULL-PATHNAME = ? THEN RETURN.
    IF plRaw THEN INPUT STREAM sFile FROM VALUE(pcFile) NO-CONVERT.
    ELSE INPUT STREAM sFile FROM VALUE(pcFile).
    REPEAT ON ENDKEY UNDO, LEAVE ON ERROR UNDO, LEAVE:
        cLine = "".
        IMPORT STREAM sFile UNFORMATTED cLine.
        n = n + 1.
        IF n > piMax THEN LEAVE.
        cLine = RIGHT-TRIM(cLine, CHR(13)).
        RUN sendLine("TEXT" + gcTab + (IF plRaw THEN wireBytes(cLine) ELSE toWire(cLine))).
    END.
    INPUT STREAM sFile CLOSE.
END PROCEDURE.

FUNCTION tempFile RETURNS CHARACTER (INPUT pcSuffix AS CHARACTER):
    giTemp = giTemp + 1.
    RETURN RIGHT-TRIM(REPLACE(SESSION:TEMP-DIRECTORY, "~\", "/"), "/") + "/oxs-"
         + gcToken + "-" + STRING(giTemp) + pcSuffix.
END FUNCTION.

PROCEDURE agentFormats:
    SESSION:SET-NUMERIC-FORMAT(",", ".").
    SESSION:DATE-FORMAT = "ymd".
END PROCEDURE.

PROCEDURE sessionFormats:
    SESSION:SET-NUMERIC-FORMAT(gcNumSep, gcNumPoint).
    SESSION:DATE-FORMAT = gcDateFormat.
END PROCEDURE.
