using UnityEngine;

public sealed class BlackProbe : MonoBehaviour
{
    Camera view;
    int count;
    bool pressed;

    void Awake()
    {
        view = GetComponent<Camera>();
        QualitySettings.vSyncCount = 0;
    }

    void Update()
    {
        pressed |= Input.GetKey(KeyCode.JoystickButton0);
        view.backgroundColor = pressed ? Color.green : Color.blue;
        if (++count == 120)
            Application.Quit(pressed ? 42 : 41);
    }
}
